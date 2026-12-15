//! Экраны S8: добавление, поиск, источники, загрузки и выбор сервиса.
//!
//! Пока экран открыт, он забирает клавиатуру целиком: буквы в поле ввода не
//! должны менять трек или тему. Сеть и файлы остаются у `main`: экран только
//! меняет `AppState` и ставит просьбы в очередь.

pub(crate) mod add;
pub(crate) mod downloads;
pub(crate) mod service;
pub(crate) mod sources;

use slmm_core::appearance::ColorRole;
use slmm_core::layout::Area;
use slmm_core::music_source::SourceTrack;
use slmm_core::queue::queue_badge;
use slmm_core::source_link::SourceKind;
use slmm_core::text::{clip, format_clock};

use crate::canvas::Canvas;
use crate::screen::input::KeyPress;
use crate::screen::render::{MARK_TEXT_CURSOR, cells, width};
use crate::screen::state::{AppState, RenderCache, Screen, ScreenAction};

pub(crate) const KEY_ENTER: i32 = 13;
pub(crate) const KEY_ESCAPE: i32 = 27;
pub(crate) const KEY_BACKSPACE: i32 = 8;

pub(crate) fn source_filter_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Local => "FILES",
        _ => "ALL",
    }
}

/// Видимые фильтры: Deezer и Spotify появятся вместе со своими источниками.
/// `Unknown` — «все доступные».
const VISIBLE_FILTERS: [SourceKind; 2] = [SourceKind::Unknown, SourceKind::Local];

pub(crate) fn next_visible_filter(current: SourceKind) -> SourceKind {
    match current {
        SourceKind::Unknown => SourceKind::Local,
        _ => SourceKind::Unknown,
    }
}

/// Открыть экран: строка ввода и ответы прошлого экрана не переезжают.
pub(crate) fn open_screen(state: &mut AppState, screen: Screen) {
    state.screen = screen;
    state.input.clear();
    add::reset_preview(state);
    state.add_busy = false;
    if screen == Screen::Sources {
        state.request(ScreenAction::FillSources);
        state.sources_report.clear();
    }
}

pub(crate) fn close_screen(state: &mut AppState) {
    state.screen = Screen::Player;
    state.input.clear();
    add::reset_preview(state);
    state.add_busy = false;
    state.sources.editing = false;
    state.sources.buffer.clear();
}

pub(crate) fn cycle_source_filter(state: &mut AppState) {
    state.source_filter = next_visible_filter(state.source_filter);
    add::reset_preview(state);
    state.notice = format!(
        "Source filter: {}",
        source_filter_label(state.source_filter)
    );
}

/// Клавиатура открытого экрана. Порядок проверок тот же, что в
/// `handleScreenKeys`: редактор поля источников, Esc, сам экран, Shift+S, ввод.
pub(crate) fn handle_screen_keys(state: &mut AppState, keys: &[KeyPress]) {
    for press in keys {
        if state.screen == Screen::Sources && state.sources.editing {
            sources::handle_editing(state, press);
            continue;
        }
        if press.code == KEY_ESCAPE {
            close_screen(state);
            state.notice = "Player".to_string();
            continue;
        }
        match state.screen {
            Screen::Downloads => {
                downloads::handle_key(state, press);
                continue;
            }
            Screen::Services => {
                service::handle_key(state, press);
                continue;
            }
            _ => {}
        }
        if press.code == i32::from(b'S') {
            // Shift+S: фильтр источника, обычная s остаётся текстом.
            cycle_source_filter(state);
            continue;
        }
        match state.screen {
            Screen::Sources => sources::handle_key(state, press),
            Screen::Add => add::handle_key(state, press),
            _ => {}
        }
    }
}

/// Кадр открытого экрана в теле окна.
pub(crate) fn render_screen(
    canvas: &mut Canvas,
    state: &AppState,
    area: &Area,
    cache: &mut RenderCache,
) {
    match state.screen {
        Screen::Add => add::render(canvas, state, area),
        Screen::Sources => sources::render(canvas, state, area, cache),
        Screen::Downloads => downloads::render(canvas, state, area, cache),
        Screen::Services => service::render(canvas, state, area),
        Screen::Player => {}
    }
}

pub(crate) fn render_filter_line(
    canvas: &mut Canvas,
    row: i32,
    column: i32,
    cells_left: i32,
    active: SourceKind,
) {
    canvas.put(row, column, "SOURCE", ColorRole::Dim);
    let mut x = column + 7;
    for filter in VISIBLE_FILTERS {
        let label = source_filter_label(filter);
        if x + width(label) - 1 > column + cells_left - 1 {
            break;
        }
        let role = if filter == active {
            ColorRole::Accent
        } else {
            ColorRole::Dim
        };
        canvas.put(row, x, label, role);
        x += width(label) + 2;
    }
}

pub(crate) fn render_title(canvas: &mut Canvas, area: &Area, title: &str) {
    if area.is_empty() {
        return;
    }
    canvas.put(
        area.top,
        area.left + 1,
        &clip(title, cells(area.width() - 2)),
        ColorRole::Bright,
    );
}

/// Строка ввода с курсором: `> текст▌`.
pub(crate) fn render_input_line(
    canvas: &mut Canvas,
    row: i32,
    column: i32,
    cells_left: i32,
    input: &str,
) {
    canvas.put(
        row,
        column,
        &clip(&format!("> {input}"), cells(cells_left - 1)),
        ColorRole::Bright,
    );
    let cursor_column = column + 2 + width(&clip(input, cells(cells_left - 3)));
    canvas.put(row, cursor_column, MARK_TEXT_CURSOR, ColorRole::Accent);
}

/// Трек в предпросмотре: плашка, название (или id), исполнитель и длительность.
pub(crate) fn preview_line(track: &SourceTrack) -> String {
    let title = if track.title.is_empty() {
        &track.id
    } else {
        &track.title
    };
    let mut line = format!("{} {title}", queue_badge(track.kind));
    if !track.artist.is_empty() {
        line.push_str("  \u{2014}  ");
        line.push_str(&track.artist);
    }
    if track.duration_ms > 0 {
        line.push_str("   ");
        line.push_str(&format_clock(track.duration_ms));
    }
    line
}
