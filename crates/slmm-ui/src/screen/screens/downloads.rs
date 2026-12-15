//! Экран загрузок: внешние треки очереди и состояние их загрузки.

use slmm_core::appearance::ColorRole;
use slmm_core::layout::{Area, list_window};
use slmm_core::text::clip;

use super::{close_screen, render_title};
use crate::canvas::Canvas;
use crate::screen::input::KeyPress;
use crate::screen::render::queue::status_role;
use crate::screen::render::{cells, width};
use crate::screen::state::{AppState, RenderCache};

/// F закрывает экран, как и открывала. Поля ввода здесь нет: в C++ остальные
/// клавиши проваливались в строку поиска, и Enter запускал поиск пустой строки.
pub(crate) fn handle_key(state: &mut AppState, press: &KeyPress) {
    if press.code == i32::from(b'f') || press.code == i32::from(b'F') {
        close_screen(state);
    }
}

pub(crate) fn render(canvas: &mut Canvas, state: &AppState, area: &Area, cache: &mut RenderCache) {
    if area.is_empty() {
        return;
    }
    let row = area.top;
    let column = area.left + 1;
    let cells_left = (area.width() - 2).max(10);
    render_title(canvas, area, "DOWNLOADS");

    let external: Vec<_> = state.playlist.iter().filter(|item| item.external).collect();
    if external.is_empty() {
        canvas.put(
            row + 2,
            column,
            "No external tracks in the queue.",
            ColorRole::Dim,
        );
        canvas.put(
            row + 3,
            column,
            "A adds a link, G searches; ENTER downloads.",
            ColorRole::Dim,
        );
        return;
    }

    let count = i32::try_from(external.len()).unwrap_or(i32::MAX);
    let visible_rows = (area.height() - 3).max(1);
    let window = list_window(0, count, visible_rows, cache.downloads_first);
    cache.downloads_first = window.first;
    let titles = (cells_left / 2).max(12);
    for offset in 0..window.rows {
        let Some(item) = usize::try_from(window.first + offset)
            .ok()
            .and_then(|index| external.get(index))
        else {
            break;
        };
        let line = row + 1 + offset;
        canvas.put(line, column, &item.badge, ColorRole::Accent);
        let title_column = column + width(&item.badge) + 1;
        canvas.put(
            line,
            title_column,
            &clip(&item.title, cells(titles)),
            ColorRole::Normal,
        );
        let status_column = title_column + titles + 1;
        if status_column <= area.right {
            canvas.put(
                line,
                status_column,
                &clip(&item.status, cells(area.right - status_column + 1)),
                status_role(&item.status, ColorRole::Dim),
            );
        }
    }
}
