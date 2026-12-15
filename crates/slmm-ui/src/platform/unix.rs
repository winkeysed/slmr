//! Терминал вне Windows: режимы и размер через `crossterm`, вывод только VT.

use std::io;

use crossterm::cursor::{Hide, Show};
use crossterm::execute;
use crossterm::style::ResetColor;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use slmm_core::Rect;

use crate::canvas::ConsoleCell;

pub(crate) const HAS_CELLS: bool = false;

#[derive(Debug)]
pub(crate) struct Restore;

impl Restore {
    pub(crate) fn vt(&self) -> bool {
        true
    }
}

pub(crate) fn enter() -> io::Result<Restore> {
    enable_raw_mode()?;
    if let Err(error) = execute!(io::stdout(), EnterAlternateScreen, Hide) {
        let _ = disable_raw_mode();
        return Err(error);
    }
    Ok(Restore)
}

pub(crate) fn leave(_restore: Restore) {
    let _ = execute!(io::stdout(), ResetColor, Show, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

pub(crate) fn size() -> Option<(usize, usize)> {
    let (width, height) = crossterm::terminal::size().ok()?;
    (width > 0 && height > 0).then(|| (usize::from(width), usize::from(height)))
}

pub(crate) fn write_cells(_cells: &[ConsoleCell], _dirty: Rect) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "запись клеток есть только у консоли Windows",
    ))
}

/// Ввод вне Windows: события `crossterm` без ожидания. Виртуальных кодов здесь нет,
/// поэтому горячие клавиши работают только на латинской раскладке, а знак вне
/// ASCII уходит в поле ввода кодом `KEY_TEXT`. Мышь вне Windows не включается.
pub(crate) fn read_input(
    keys: &mut Vec<crate::screen::input::KeyPress>,
    _clicks: &mut Vec<crate::screen::input::MouseClick>,
) -> bool {
    use std::time::Duration;

    use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, poll, read};
    use slmm_core::keys::{
        KEY_DOWN, KEY_END, KEY_HOME, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_RIGHT, KEY_UP,
    };

    use crate::screen::input::{KEY_TEXT, KeyPress};

    const BATCH: usize = 32;
    while keys.len() < BATCH {
        match poll(Duration::ZERO) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => return false,
        }
        let Ok(event) = read() else {
            return false;
        };
        let Event::Key(event) = event else {
            continue;
        };
        if event.kind == KeyEventKind::Release {
            continue;
        }
        if event.modifiers.contains(KeyModifiers::CONTROL) {
            // В raw-режиме Ctrl+C не шлёт сигнал: считаем его просьбой выйти, как в
            // консоли Windows. Остальные сочетания с Ctrl не должны стать буквой.
            if event.code == KeyCode::Char('c') {
                return false;
            }
            continue;
        }
        let press = match event.code {
            KeyCode::Char(c) if c.is_ascii() && !c.is_ascii_control() => KeyPress::ascii(c),
            KeyCode::Char(c) if !c.is_control() => KeyPress::typed(KEY_TEXT, c),
            KeyCode::Enter => KeyPress::key(13),
            KeyCode::Esc => KeyPress::key(27),
            KeyCode::Backspace => KeyPress::key(8),
            KeyCode::Tab => KeyPress::key(9),
            KeyCode::Up => KeyPress::key(KEY_UP),
            KeyCode::Down => KeyPress::key(KEY_DOWN),
            KeyCode::Left => KeyPress::key(KEY_LEFT),
            KeyCode::Right => KeyPress::key(KEY_RIGHT),
            KeyCode::PageUp => KeyPress::key(KEY_PAGE_UP),
            KeyCode::PageDown => KeyPress::key(KEY_PAGE_DOWN),
            KeyCode::Home => KeyPress::key(KEY_HOME),
            KeyCode::End => KeyPress::key(KEY_END),
            _ => continue,
        };
        keys.push(press);
    }
    true
}
