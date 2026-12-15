//! Консоль Windows: те же вызовы, что в `terminal.cpp` и `Canvas::presentCells`.
//!
//! Единственное место с `unsafe` в крейте. Все вызовы идут через маленькие
//! безопасные обёртки: каждая функция Win32 получает хэндл стандартного потока
//! и указатели на локальные структуры, которые живут дольше вызова.

use std::io::{self, Write};

use slmm_core::Rect;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    CHAR_INFO, CHAR_INFO_0, CONSOLE_CURSOR_INFO, CONSOLE_SCREEN_BUFFER_INFO, COORD,
    FillConsoleOutputAttribute, FillConsoleOutputCharacterW, GetConsoleCursorInfo, GetConsoleMode,
    GetConsoleScreenBufferInfo, GetConsoleWindow, GetLargestConsoleWindowSize,
    GetNumberOfConsoleInputEvents, GetStdHandle, INPUT_RECORD, KEY_EVENT, MOUSE_EVENT,
    MOUSE_WHEELED, ReadConsoleInputW, SHIFT_PRESSED, SMALL_RECT, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleCP, SetConsoleCursorInfo, SetConsoleCursorPosition,
    SetConsoleMode, SetConsoleOutputCP, SetConsoleScreenBufferSize, SetConsoleWindowInfo,
    WriteConsoleOutputW,
};

use crate::canvas::ConsoleCell;
use crate::screen::input::{KeyPress, MouseClick};
use crate::terminal::console_mode::{ENABLE_MOUSE_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING};
use crate::terminal::{VT_ENTER, VT_LEAVE, expand_target, plain_input_mode, resize_sequence};

pub(crate) const HAS_CELLS: bool = true;

const CP_UTF8: u32 = 65001;

/// Что вернуть при выходе. Хэндлы не хранятся (они не `Send`), за ними
/// `GetStdHandle` ходит заново и отдаёт те же самые.
#[derive(Debug)]
pub(crate) struct Restore {
    old_input: Option<u32>,
    old_output: Option<u32>,
    vt: bool,
}

impl Restore {
    pub(crate) fn vt(&self) -> bool {
        self.vt
    }
}

pub(crate) fn enter() -> io::Result<Restore> {
    // SAFETY: без указателей; ошибка (нет консоли) не мешает работе.
    unsafe {
        SetConsoleOutputCP(CP_UTF8);
        SetConsoleCP(CP_UTF8);
    }
    let output = std_handle(STD_OUTPUT_HANDLE);
    let input = std_handle(STD_INPUT_HANDLE);
    if let Some(output) = output {
        expand_window(output);
    }

    let mut restore = Restore {
        old_input: None,
        old_output: None,
        vt: false,
    };
    // Без VT-режима альтернативный экран недоступен: рисуем поверх обычного.
    if let Some((output, mode)) = output.and_then(|h| console_mode(h).map(|mode| (h, mode))) {
        if set_console_mode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) {
            restore.vt = true;
            restore.old_output = Some(mode);
        }
    }
    if let Some((input, mode)) = input.and_then(|h| console_mode(h).map(|mode| (h, mode))) {
        let plain = plain_input_mode(mode);
        // Терминал, который мышь не отдаёт, просто возвращается к обычному вводу.
        if set_console_mode(input, plain | ENABLE_MOUSE_INPUT) || set_console_mode(input, plain) {
            restore.old_input = Some(mode);
        }
    }

    if restore.vt {
        if let Some(sequence) = size().and_then(resize_sequence) {
            write_stdout(&sequence);
        }
        write_stdout(VT_ENTER);
    } else if let Some(output) = output {
        fill_screen(output);
        set_cursor_visible(output, false);
    }
    Ok(restore)
}

pub(crate) fn leave(restore: Restore) {
    let output = std_handle(STD_OUTPUT_HANDLE);
    if restore.vt {
        write_stdout(VT_LEAVE);
    } else if let Some(output) = output {
        fill_screen(output);
        set_cursor_visible(output, true);
    }
    if let (Some(input), Some(mode)) = (std_handle(STD_INPUT_HANDLE), restore.old_input) {
        set_console_mode(input, mode);
    }
    if let (Some(output), Some(mode)) = (output, restore.old_output) {
        set_console_mode(output, mode);
    }
}

pub(crate) fn size() -> Option<(usize, usize)> {
    let info = screen_info(std_handle(STD_OUTPUT_HANDLE)?)?;
    let (width, height) = window_size(&info);
    Some((usize::try_from(width).ok()?, usize::try_from(height).ok()?))
        .filter(|(w, h)| *w > 0 && *h > 0)
}

/// Один `WriteConsoleOutputW` на прямоугольник. Буфер — ровно этот прямоугольник,
/// поэтому читается с (0, 0).
pub(crate) fn write_cells(cells: &[ConsoleCell], dirty: Rect) -> io::Result<()> {
    let width = short(dirty.width())?;
    let height = short(dirty.height())?;
    if width <= 0 || height <= 0 || cells.len() != (dirty.width() * dirty.height()) as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "размер буфера не совпадает с прямоугольником",
        ));
    }
    let output = std_handle(STD_OUTPUT_HANDLE)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "нет консоли вывода"))?;
    let buffer: Vec<CHAR_INFO> = cells
        .iter()
        .map(|cell| CHAR_INFO {
            Char: CHAR_INFO_0 {
                UnicodeChar: cell.ch,
            },
            Attributes: cell.attributes,
        })
        .collect();
    let mut region = SMALL_RECT {
        Left: short(dirty.x0)?,
        Top: short(dirty.y0)?,
        Right: short(dirty.x1)?,
        Bottom: short(dirty.y1)?,
    };
    // SAFETY: `buffer` содержит ровно width×height клеток (проверено выше) и живёт
    // до конца вызова; `region` — локальная переменная.
    let ok = unsafe {
        WriteConsoleOutputW(
            output,
            buffer.as_ptr(),
            COORD {
                X: width,
                Y: height,
            },
            COORD { X: 0, Y: 0 },
            &mut region,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn short(value: i32) -> io::Result<i16> {
    i16::try_from(value)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "координата вне консоли"))
}

fn write_stdout(text: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

fn std_handle(which: u32) -> Option<HANDLE> {
    // SAFETY: без указателей, только чтение хэндла процесса.
    let handle = unsafe { GetStdHandle(which) };
    (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(handle)
}

fn console_mode(handle: HANDLE) -> Option<u32> {
    let mut mode = 0u32;
    // SAFETY: `mode` — локальная переменная.
    (unsafe { GetConsoleMode(handle, &mut mode) } != 0).then_some(mode)
}

fn set_console_mode(handle: HANDLE, mode: u32) -> bool {
    // SAFETY: без указателей.
    unsafe { SetConsoleMode(handle, mode) != 0 }
}

fn screen_info(handle: HANDLE) -> Option<CONSOLE_SCREEN_BUFFER_INFO> {
    // SAFETY: структура из чисел, нули — допустимое значение; указатель локальный.
    let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
    (unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } != 0).then_some(info)
}

fn window_size(info: &CONSOLE_SCREEN_BUFFER_INFO) -> (i32, i32) {
    let window = info.srWindow;
    (
        i32::from(window.Right) - i32::from(window.Left) + 1,
        i32::from(window.Bottom) - i32::from(window.Top) + 1,
    )
}

/// Окно консоли запускается мелким, а раскладка в нём не читается. Тянем до
/// удобного размера (`expand_target`). В Windows Terminal размером владеет сам
/// терминал, и вызов может ничего не изменить — это нормально.
fn expand_window(output: HANDLE) {
    // SAFETY: без аргументов.
    if unsafe { GetConsoleWindow() }.is_null() {
        return;
    }
    let Some(info) = screen_info(output) else {
        return;
    };
    // SAFETY: без указателей.
    let largest = unsafe { GetLargestConsoleWindowSize(output) };
    let Some((width, height)) = expand_target(
        window_size(&info),
        (i32::from(largest.X), i32::from(largest.Y)),
    ) else {
        return;
    };
    let (Ok(width), Ok(height)) = (i16::try_from(width), i16::try_from(height)) else {
        return;
    };
    // Буфер не бывает уже окна: сначала расширяем его, потом ставим окно.
    if info.dwSize.X < width || info.dwSize.Y < height {
        let buffer = COORD {
            X: info.dwSize.X.max(width),
            Y: info.dwSize.Y.max(height),
        };
        // SAFETY: без указателей.
        unsafe { SetConsoleScreenBufferSize(output, buffer) };
    }
    let rect = SMALL_RECT {
        Left: 0,
        Top: 0,
        Right: width - 1,
        Bottom: height - 1,
    };
    // SAFETY: `rect` — локальная переменная.
    unsafe { SetConsoleWindowInfo(output, 1, &rect) };
}

/// Без VT альтернативного экрана нет: чистим буфер сами. Атрибут — текущий
/// цвет консоли (в C++ здесь стояла роль `Color::Normal` = 0, то есть чёрный на чёрном).
fn fill_screen(output: HANDLE) {
    let Some(info) = screen_info(output) else {
        return;
    };
    let cells = u32::from(info.dwSize.X.max(0).unsigned_abs())
        * u32::from(info.dwSize.Y.max(0).unsigned_abs());
    let home = COORD { X: 0, Y: 0 };
    let mut written = 0u32;
    // SAFETY: `written` — локальная переменная, число клеток в пределах буфера.
    unsafe {
        FillConsoleOutputCharacterW(output, u16::from(b' '), cells, home, &mut written);
        FillConsoleOutputAttribute(output, info.wAttributes, cells, home, &mut written);
        SetConsoleCursorPosition(output, home);
    }
}

fn set_cursor_visible(output: HANDLE, visible: bool) {
    // SAFETY: структура из чисел; указатели локальные.
    unsafe {
        let mut cursor: CONSOLE_CURSOR_INFO = std::mem::zeroed();
        if GetConsoleCursorInfo(output, &mut cursor) != 0 {
            cursor.bVisible = i32::from(visible);
            SetConsoleCursorInfo(output, &cursor);
        }
    }
}

/// Событий за один кадр: лишнее остаётся в очереди консоли и придёт следующим кадром.
const INPUT_BATCH: usize = 32;

/// Порт `readInput` из `screen.cpp`. Через `ReadConsoleInputW`, а не через символы:
/// код клавиши не зависит от раскладки. Отпускание клавиш, двойные нажатия и
/// движение мыши без кнопки отбрасываются. Координаты мыши консоль отдаёт в
/// клетках всего буфера, поэтому из них вычитается левый верхний угол окна.
pub(crate) fn read_input(keys: &mut Vec<KeyPress>, clicks: &mut Vec<MouseClick>) -> bool {
    let Some(input) = std_handle(STD_INPUT_HANDLE) else {
        return false;
    };
    let mut pending: u32 = 0;
    // SAFETY: `pending` — локальная переменная, живёт дольше вызова.
    if unsafe { GetNumberOfConsoleInputEvents(input, &mut pending) } == 0 {
        return false;
    }
    if pending == 0 {
        return true;
    }

    let (origin_x, origin_y) = std_handle(STD_OUTPUT_HANDLE)
        .and_then(screen_info)
        .map(|info| (i32::from(info.srWindow.Left), i32::from(info.srWindow.Top)))
        .unwrap_or((0, 0));

    // SAFETY: INPUT_RECORD — простая C-структура, нули в ней допустимы.
    let mut records: [INPUT_RECORD; INPUT_BATCH] = unsafe { std::mem::zeroed() };
    let want = pending.min(INPUT_BATCH as u32);
    let mut read: u32 = 0;
    // SAFETY: буфер вмещает `want` записей, обе переменные живут дольше вызова.
    if unsafe { ReadConsoleInputW(input, records.as_mut_ptr(), want, &mut read) } == 0 {
        return false;
    }

    for record in records.iter().take(read as usize) {
        let kind = wide(record.EventType);
        if kind == wide(KEY_EVENT) {
            // SAFETY: тип события — KEY_EVENT, значит в объединении лежит KeyEvent.
            let event = unsafe { record.Event.KeyEvent };
            if event.bKeyDown == 0 {
                continue;
            }
            let shift = event.dwControlKeyState & wide(SHIFT_PRESSED) != 0;
            // SAFETY: оба поля объединения — целые числа, любое значение допустимо.
            let unit = unsafe { event.uChar.UnicodeChar };
            let code = slmm_core::keys::normalize_key(
                i32::from(event.wVirtualKeyCode),
                shift,
                i32::from(unit),
            );
            if code == 0 {
                continue;
            }
            // Суррогатные пары консоль отдаёт поодиночке: такой символ не берём.
            let character = char::from_u32(u32::from(unit)).filter(|c| !c.is_control());
            keys.push(KeyPress { code, character });
            continue;
        }
        if kind != wide(MOUSE_EVENT) {
            continue;
        }
        // SAFETY: тип события — MOUSE_EVENT, значит в объединении лежит MouseEvent.
        let event = unsafe { record.Event.MouseEvent };
        let mut click = MouseClick {
            row: i32::from(event.dwMousePosition.Y) - origin_y + 1,
            column: i32::from(event.dwMousePosition.X) - origin_x + 1,
            wheel: 0,
        };
        if event.dwEventFlags == wide(MOUSE_WHEELED) {
            // Верхнее слово — знаковый шаг колеса.
            let notch = (event.dwButtonState >> 16) as u16 as i16;
            click.wheel = i32::from(notch.signum());
        } else if event.dwEventFlags != 0 || event.dwButtonState == 0 {
            continue;
        }
        if click.row > 0 && click.column > 0 {
            clicks.push(click);
        }
    }
    true
}

/// Константы и поля событий в `windows-sys` бывают `u16` и `u32`: одна обёртка
/// приводит их к общему типу без предположений о версии крейта.
fn wide(value: impl Into<u32>) -> u32 {
    value.into()
}
