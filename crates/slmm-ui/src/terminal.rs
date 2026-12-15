//! Терминал: кодировка, режимы ввода и вывода, альтернативный экран. Порт
//! `src/ui/terminal.*`.
//!
//! [`Terminal`] по RAII возвращает курсор, экран и режимы, поэтому в `main`
//! ничего не восстанавливается вручную. Восстановление идёт и из `Drop` (при
//! раскрутке паники тоже), и из паник-хука [`install_panic_hook`]: хук срабатывает
//! до печати сообщения, иначе оно ушло бы в альтернативный экран и пропало.
//! Повторное восстановление ничего не делает.
//!
//! На Windows — те же вызовы консоли, что в C++ (вариант A): Ctrl+C остаётся
//! сигналом, мышь включается вместе с `ENABLE_EXTENDED_FLAGS`, окно тянется до 100×30.
//! Вне Windows режимы ставит `crossterm`.

use std::io::{self, Write};
use std::marker::PhantomData;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use slmm_core::Rect;

use crate::canvas::{ConsoleCell, Surface};
use crate::platform;

/// Ниже этого плееру тесно: 72×22 он переживает, но колонки сжимаются в щели.
pub const PREFERRED_COLUMNS: i32 = 100;
pub const PREFERRED_ROWS: i32 = 30;

/// Размер, если консоль не ответила (вывод перенаправлен и т. п.).
pub const FALLBACK_SIZE: (usize, usize) = (120, 36);

/// Вход в альтернативный экран и скрытие курсора.
#[cfg_attr(not(windows), allow(dead_code))] // нужно только консоли Windows
pub(crate) const VT_ENTER: &str = "\x1b[?1049h\x1b[?25l";
/// Сброс цвета, курсор обратно, выход из альтернативного экрана.
#[cfg_attr(not(windows), allow(dead_code))] // нужно только консоли Windows
pub(crate) const VT_LEAVE: &str = "\x1b[0m\x1b[?25h\x1b[?1049l";

/// Флаги режима консоли Win32. Значения фиксированы в `wincon.h`; здесь они
/// числами, чтобы расчёт режима проверялся тестами на любой ОС.
#[allow(dead_code)] // часть флагов нужна только тестам или только Windows
pub(crate) mod console_mode {
    pub const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    pub const ENABLE_LINE_INPUT: u32 = 0x0002;
    pub const ENABLE_ECHO_INPUT: u32 = 0x0004;
    pub const ENABLE_MOUSE_INPUT: u32 = 0x0010;
    pub const ENABLE_QUICK_EDIT_MODE: u32 = 0x0040;
    pub const ENABLE_EXTENDED_FLAGS: u32 = 0x0080;
    pub const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
}

/// Режим ввода без эха, строчного ввода и быстрого выделения. Обработка Ctrl+C
/// (`ENABLE_PROCESSED_INPUT`) не трогается. Мышь добавляет вызывающий: без
/// `ENABLE_EXTENDED_FLAGS` левая кнопка осталась бы выделением текста, а не событием.
#[cfg_attr(not(windows), allow(dead_code))] // нужно только консоли Windows
pub(crate) fn plain_input_mode(mode: u32) -> u32 {
    use console_mode::*;
    (mode & !ENABLE_ECHO_INPUT & !ENABLE_LINE_INPUT & !ENABLE_QUICK_EDIT_MODE)
        | ENABLE_EXTENDED_FLAGS
}

/// До какого размера тянуть окно консоли: до 100×30, но не больше того, что
/// влезает на экран. Только расширяем: широкое, но низкое окно не станет уже.
/// `None` — трогать окно не нужно.
#[cfg_attr(not(windows), allow(dead_code))] // нужно только консоли Windows
pub(crate) fn expand_target(current: (i32, i32), largest: (i32, i32)) -> Option<(i32, i32)> {
    let (width, height) = current;
    if width >= PREFERRED_COLUMNS && height >= PREFERRED_ROWS {
        return None;
    }
    if largest.0 <= 0 || largest.1 <= 0 {
        return None;
    }
    let target_width = width.max(PREFERRED_COLUMNS.min(largest.0));
    let target_height = height.max(PREFERRED_ROWS.min(largest.1));
    if target_width <= width && target_height <= height {
        return None;
    }
    Some((target_width, target_height))
}

/// XTWINOPS 8 растягивает окно терминала (Windows Terminal это умеет, conhost
/// последовательность игнорирует — ему хватило `SetConsoleWindowInfo`).
#[cfg_attr(not(windows), allow(dead_code))] // нужно только консоли Windows
pub(crate) fn resize_sequence(size: (usize, usize)) -> Option<String> {
    let small = size.0 < PREFERRED_COLUMNS as usize || size.1 < PREFERRED_ROWS as usize;
    small.then(|| format!("\x1b[8;{PREFERRED_ROWS};{PREFERRED_COLUMNS}t"))
}

/// Что вернуть при выходе. Живёт в глобальной ячейке, чтобы до неё дотянулся
/// паник-хук; забирается один раз.
static ACTIVE: Mutex<Option<platform::Restore>> = Mutex::new(None);

fn active() -> MutexGuard<'static, Option<platform::Restore>> {
    // Отравленный мьютекс не повод оставить терминал сломанным.
    ACTIVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Вернуть терминал в исходное состояние. Безопасно вызывать сколько угодно
/// раз: второй вызов ничего не делает.
pub fn restore_terminal() {
    let taken = active().take();
    if let Some(restore) = taken {
        platform::leave(restore);
    }
}

/// Паник-хук, который сначала восстанавливает терминал, а потом отдаёт панику
/// прежнему хуку (он печатает сообщение). Нужен и при `panic = "abort"`: тогда
/// `Drop` не вызывается вовсе. Вызывается один раз в начале `main`.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Паника могла случиться под захваченным `ACTIVE`: тогда не ждём,
        // иначе хук повиснет навсегда.
        let taken = match ACTIVE.try_lock() {
            Ok(mut guard) => guard.take(),
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().take(),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(restore) = taken {
            platform::leave(restore);
        }
        previous(info);
    }));
}

/// Консоль плеера. Одна на процесс и только в главном потоке: хэндлы консоли
/// в поток не передаются (`reRust.md` §6.1, п. 5), поэтому тип не `Send`.
#[derive(Debug)]
pub struct Terminal {
    vt: bool,
    start: Instant,
    _main_thread: PhantomData<*const ()>,
}

impl Terminal {
    /// Перевести консоль в режим плеера. Второй живой `Terminal` — ошибка
    /// `AlreadyExists`.
    pub fn new() -> io::Result<Self> {
        let mut active = active();
        if active.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "терминал уже открыт",
            ));
        }
        let restore = platform::enter()?;
        let vt = restore.vt();
        *active = Some(restore);
        Ok(Self {
            vt,
            start: Instant::now(),
            _main_thread: PhantomData,
        })
    }

    /// Видимая область в клетках: (ширина, высота).
    pub fn size(&self) -> (usize, usize) {
        platform::size().unwrap_or(FALLBACK_SIZE)
    }

    /// Терминал обрабатывает управляющие последовательности: от этого зависит,
    /// можно ли выводить RGB-темы (`Canvas::set_vt`).
    pub fn vt(&self) -> bool {
        self.vt
    }

    /// Время от запуска: по нему двигаются анимации, независимо от частоты
    /// кадров.
    pub fn uptime(&self) -> Duration {
        self.start.elapsed()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore_terminal();
    }
}

impl Surface for Terminal {
    fn has_cells(&self) -> bool {
        platform::HAS_CELLS
    }

    fn write_cells(&mut self, cells: &[ConsoleCell], dirty: Rect) -> io::Result<()> {
        platform::write_cells(cells, dirty)
    }

    fn write_vt(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut out = io::stdout().lock();
        out.write_all(bytes)?;
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::console_mode::*;
    use super::*;

    #[test]
    fn input_mode_drops_echo_line_and_quick_edit_but_keeps_ctrl_c() {
        let before =
            ENABLE_PROCESSED_INPUT | ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_QUICK_EDIT_MODE;
        assert_eq!(
            plain_input_mode(before),
            ENABLE_PROCESSED_INPUT | ENABLE_EXTENDED_FLAGS
        );
        assert_eq!(plain_input_mode(0), ENABLE_EXTENDED_FLAGS);
    }

    #[test]
    fn window_grows_to_preferred_size_only() {
        // Уже достаточно большое — не трогаем.
        assert_eq!(expand_target((120, 40), (200, 80)), None);
        assert_eq!(expand_target((100, 30), (200, 80)), None);
        // Мелкое — до 100×30.
        assert_eq!(expand_target((80, 25), (200, 80)), Some((100, 30)));
        // Широкое, но низкое: ширина не уменьшается.
        assert_eq!(expand_target((160, 20), (200, 80)), Some((160, 30)));
        // Экран меньше желаемого — сколько влезает.
        assert_eq!(expand_target((80, 25), (90, 28)), Some((90, 28)));
        // Расширять некуда или консоль не ответила.
        assert_eq!(expand_target((80, 25), (80, 25)), None);
        assert_eq!(expand_target((80, 25), (0, 0)), None);
    }

    #[test]
    fn xtwinops_only_for_small_window() {
        assert_eq!(resize_sequence((80, 25)).as_deref(), Some("\x1b[8;30;100t"));
        assert_eq!(
            resize_sequence((100, 20)).as_deref(),
            Some("\x1b[8;30;100t")
        );
        assert_eq!(resize_sequence((100, 30)), None);
    }

    #[test]
    fn restore_without_terminal_is_a_no_op() {
        restore_terminal();
        restore_terminal();
    }
}
