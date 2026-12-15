//! Справка по клавишам и строка подсказок внизу.

use slmm_core::appearance::{ColorRole, LayoutMode, theme_title};
use slmm_core::layout::Area;
use slmm_core::text::clip;

use super::{KeyHint, cells, put_hints};
use crate::canvas::Canvas;
use crate::screen::state::{AppState, Focus, Screen};

const HELP_HINTS: &[KeyHint] = &[("H", "close help"), ("Q", "quit")];
const ADD_HINTS: &[KeyHint] = &[
    ("ENTER", "resolve/add"),
    ("SHIFT+S", "source"),
    ("ESC", "close"),
];

const SOURCES_HINTS: &[KeyHint] = &[
    ("UP/DOWN", "move"),
    ("ENTER", "edit/apply"),
    ("SPACE", "toggle"),
    ("ESC", "close"),
];
const DOWNLOADS_HINTS: &[KeyHint] = &[("ESC", "close"), ("F", "close")];
const SERVICES_HINTS: &[KeyHint] = &[("UP/DOWN", "choose"), ("ENTER", "open"), ("ESC", "close")];
const EDITOR_HINTS: &[KeyHint] = &[
    ("SPACE", "stamp"),
    ("BACKSPACE", "back"),
    ("S", "save"),
    ("ESC", "close"),
];
const QUEUE_HINTS: &[KeyHint] = &[
    ("UP/DOWN", "move"),
    ("PGUP/PGDN", "page"),
    ("HOME/END", "edges"),
    ("ENTER", "play"),
    ("TAB", "player"),
    ("Q", "quit"),
];
const COMPACT_HINTS: &[KeyHint] = &[
    ("SPACE", "pause"),
    ("<-/->", "seek"),
    ("TAB", "queue"),
    ("A", "add"),
    ("0", "sources"),
    ("H", "help"),
    ("Q", "quit"),
];
const MEDIUM_HINTS: &[KeyHint] = &[
    ("SPACE", "pause"),
    ("<-/->", "seek"),
    ("+/-", "vol"),
    ("TAB", "queue"),
    ("N/P", "track"),
    ("A", "add"),
    ("0", "sources"),
    ("T", "view"),
    ("K", "theme"),
    ("H", "help"),
    ("Q", "quit"),
];
const FULL_HINTS: &[KeyHint] = &[
    ("SPACE", "pause"),
    ("<-/->", "seek"),
    ("UP/DOWN", "vol"),
    ("1-9", "jump"),
    ("[ ]", "step"),
    ("M", "mute"),
    ("L", "repeat"),
    ("TAB", "queue"),
    ("N/P", "track"),
    ("A", "add"),
    ("0", "sources"),
    ("F", "downloads"),
    ("Y", "lyrics"),
    ("X", "service"),
    ("W", "clear cache"),
    ("T", "view"),
    ("K", "theme"),
    ("B", "bars"),
    ("V", "layout"),
    ("C", "center"),
    ("Z", "cover"),
    ("{/}", "speed"),
    ("E", "editor"),
    ("H", "help"),
    ("Q", "quit"),
];

/// Подсказки всегда про то, что сейчас работает: фокус, редактор и справка
/// меняют набор клавиш, а не только текст.
pub(crate) fn footer_hints(state: &AppState, area_width: i32) -> &'static [KeyHint] {
    if state.help_mode {
        return HELP_HINTS;
    }
    match state.screen {
        Screen::Add => return ADD_HINTS,
        Screen::Sources => return SOURCES_HINTS,
        Screen::Downloads => return DOWNLOADS_HINTS,
        Screen::Services => return SERVICES_HINTS,
        Screen::Player => {}
    }
    if state.edit_mode {
        return EDITOR_HINTS;
    }
    if state.focus == Focus::Playlist {
        return QUEUE_HINTS;
    }
    if area_width < 80 || state.layout_mode == LayoutMode::Compact {
        return COMPACT_HINTS;
    }
    if area_width < 112 {
        return MEDIUM_HINTS;
    }
    FULL_HINTS
}

pub(crate) fn render_footer(canvas: &mut Canvas, state: &AppState, area: &Area) {
    put_hints(canvas, area, footer_hints(state, area.width()));
}

/// Клавиши справки и их действия, в порядке колонок.
pub(crate) const HELP_KEYS: &[KeyHint] = &[
    ("Space", "Pause / resume"),
    ("Left / Right", "Seek by step"),
    ("[ / ]", "Seek step"),
    ("1-9", "Jump to 10-90%"),
    ("Up / Down", "Volume"),
    ("+ / -", "Volume"),
    ("M", "Mute"),
    ("L", "Repeat"),
    ("R", "Restart"),
    ("N / P", "Next / prev"),
    ("Home / End", "Track edges"),
    (", / .", "Lyrics 0.1s"),
    ("< / >", "Lyrics 1s"),
    ("\\", "Reset offset"),
    ("T", "Lyrics view"),
    ("PgUp / PgDn", "Visible lines"),
    ("E", "Timing editor"),
    ("Tab", "Switch panel"),
    ("Enter", "Play selected"),
    ("Click", "Play, seek, volume"),
    ("Wheel", "Queue / volume"),
    ("H / ?", "Close help"),
    ("Q / Esc", "Quit"),
    ("K", "Next theme"),
    ("B", "Bar characters"),
    ("V", "Layout mode"),
    ("C", "Center art/text"),
    ("Z / Shift+Z", "Cover scale"),
    ("Shift+[ / ]", "Cover speed"),
    ("A", "Add by link"),
    ("S", "Source filter"),
    ("X", "Open in service"),
    ("Y", "Fetch LRC"),
    ("W", "Clear cache"),
    ("F", "Downloads"),
    ("0", "Sources settings"),
];

pub(crate) fn render_help(canvas: &mut Canvas, area: &Area, state: &AppState) {
    const KEY_CELLS: i32 = 14;
    const COLUMN_GAP: i32 = 3;
    if area.is_empty() {
        return;
    }
    let count = i32::try_from(HELP_KEYS.len()).unwrap_or(i32::MAX);
    let columns = if area.width() >= 116 { 3 } else { 2 };
    let rows = (count + columns - 1) / columns;
    let column_width = (area.width() - COLUMN_GAP * (columns - 1)) / columns;

    canvas.put(area.top, area.left, "Keyboard and mouse", ColorRole::Bright);
    // Текущее оформление — тут же: справка объясняет и его, а не только клавиши.
    let appearance = format!(
        "Theme {}   Bars {}   Layout {}   Cover {}%   Speed {}%   {}",
        theme_title(state.theme),
        state.bar_style.title(),
        state.layout_mode.title(),
        state.art_scale,
        state.art_speed,
        if state.center {
            "centered"
        } else {
            "left-aligned"
        }
    );
    canvas.put(
        area.top + 1,
        area.left,
        &clip(&appearance, cells(area.width())),
        ColorRole::Dim,
    );

    let top = area.top + 3;
    for (index, (key, action)) in (0..).zip(HELP_KEYS.iter()) {
        let column = index / rows;
        let row = top + index % rows;
        if column_width <= KEY_CELLS + 6 {
            break;
        }
        // В C++ здесь был `break`: на низком окне первая колонка упиралась в низ и
        // остальные колонки не рисовались вовсе. Теперь пропадает только хвост.
        if row > area.bottom {
            continue;
        }
        let x = area.left + column * (column_width + COLUMN_GAP);
        canvas.put(row, x, key, ColorRole::Bright);
        canvas.put(
            row,
            x + KEY_CELLS,
            &clip(action, cells(column_width - KEY_CELLS)),
            ColorRole::Dim,
        );
    }
}
