//! Экран «OPEN IN»: в каком сервисе открыть играющий трек.

use slmm_core::appearance::ColorRole;
use slmm_core::keys::{KEY_DOWN, KEY_END, KEY_HOME, KEY_UP};
use slmm_core::layout::Area;
use slmm_core::queue::queue_badge;
use slmm_core::source_link::SourceKind;
use slmm_core::text::clip;

use super::{KEY_ENTER, close_screen, render_title};
use crate::canvas::Canvas;
use crate::screen::input::KeyPress;
use crate::screen::render::{MARK_CURSOR, cells, width};
use crate::screen::state::{AppState, ScreenAction};

/// Сервисы, в которые можно открыть трек. Deezer и Spotify появятся вместе со
/// своими источниками.
pub(crate) const SERVICES: [(SourceKind, &str); 1] = [(SourceKind::Spotify, "Spotify")];

pub(crate) fn handle_key(state: &mut AppState, press: &KeyPress) {
    let last = SERVICES.len() - 1;
    match press.code {
        KEY_UP => state.service_cursor = state.service_cursor.saturating_sub(1),
        KEY_DOWN => state.service_cursor = (state.service_cursor + 1).min(last),
        KEY_HOME => state.service_cursor = 0,
        KEY_END => state.service_cursor = last,
        KEY_ENTER => {
            let (kind, _) = SERVICES[state.service_cursor.min(last)];
            state.request(ScreenAction::OpenService(kind));
            close_screen(state);
        }
        _ => {}
    }
}

pub(crate) fn render(canvas: &mut Canvas, state: &AppState, area: &Area) {
    if area.is_empty() {
        return;
    }
    let row = area.top;
    let column = area.left + 1;
    let cells_left = (area.width() - 2).max(10);
    render_title(canvas, area, "OPEN IN");

    let source = state.track.source;
    if state.track.index.is_none() {
        canvas.put(
            row + 2,
            column,
            "No track selected: the queue is empty.",
            ColorRole::Dim,
        );
        canvas.put(row + 4, column, "ESC closes", ColorRole::Dim);
        return;
    }
    if matches!(source, SourceKind::Local | SourceKind::Unknown) {
        canvas.put(
            row + 2,
            column,
            "This track is a local file: there is no web page to open.",
            ColorRole::Dim,
        );
        canvas.put(row + 4, column, "ESC closes", ColorRole::Dim);
        return;
    }

    let title = if state.track.title.is_empty() {
        &state.track.artist
    } else {
        &state.track.title
    };
    canvas.put(
        row + 2,
        column,
        &clip(&format!("Track: {title}"), cells(cells_left)),
        ColorRole::Dim,
    );

    let cursor = state.service_cursor.min(SERVICES.len() - 1);
    for (offset, (index, (kind, name))) in (0..).zip(SERVICES.iter().enumerate()) {
        let line = row + 4 + offset;
        if line > area.bottom - 3 {
            break;
        }
        let active = index == cursor;
        let (mark, mark_role) = if active {
            (MARK_CURSOR, ColorRole::Selected)
        } else {
            (" ", ColorRole::Dim)
        };
        canvas.put(line, column, mark, mark_role);
        let badge = queue_badge(*kind);
        let badge_column = column + 2;
        let badge_role = if active {
            ColorRole::SelectedDim
        } else {
            ColorRole::Dim
        };
        canvas.put(line, badge_column, badge, badge_role);
        let name_column = badge_column + width(badge) + 1;
        let name_role = if active {
            ColorRole::Selected
        } else {
            ColorRole::Normal
        };
        canvas.put(line, name_column, name, name_role);
        if *kind == source {
            let tail_column = name_column + width(name) + 2;
            if tail_column <= area.right {
                canvas.put(line, tail_column, "current source", ColorRole::Dim);
            }
        }
    }

    let count = i32::try_from(SERVICES.len()).unwrap_or(0);
    let hint_row = (area.bottom - 1).min(row + 5 + count);
    if hint_row >= row + 4 + count {
        canvas.put(
            hint_row,
            column,
            "UP/DOWN chooses, ENTER opens, ESC closes",
            ColorRole::Dim,
        );
    }
}
