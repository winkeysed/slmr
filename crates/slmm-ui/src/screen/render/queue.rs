//! Панель очереди под обложкой.

use slmm_core::appearance::ColorRole;
use slmm_core::layout::{Area, list_window};
use slmm_core::text::{clip, pad_cells};

use super::{MARK_CURSOR, MARK_PLAY, cells, pad_left, width};
use crate::canvas::Canvas;
use crate::screen::state::{AppState, RenderCache};

/// Состояние загрузки с ошибкой показывается тревожным цветом.
pub(crate) fn status_role(status: &str, normal: ColorRole) -> ColorRole {
    if status.starts_with("error") {
        ColorRole::Alert
    } else {
        normal
    }
}

pub(crate) fn render_playlist(
    canvas: &mut Canvas,
    state: &AppState,
    area: &Area,
    cache: &mut RenderCache,
) {
    cache.playlist_area = Area::EMPTY;
    if area.is_empty() || area.height() <= 0 || area.width() < 12 {
        return;
    }

    let Some(cursor) = state.queue_cursor() else {
        canvas.put(
            area.top,
            area.left,
            &clip("No tracks in the music folder", cells(area.width())),
            ColorRole::Dim,
        );
        return;
    };
    let count = i32::try_from(state.playlist.len()).unwrap_or(i32::MAX);
    let cursor_row = i32::try_from(cursor).unwrap_or(0);
    let window = list_window(cursor_row, count, area.height(), cache.playlist_first);
    cache.playlist_first = window.first;
    cache.playlist_area = Area {
        top: area.top,
        bottom: area.top + window.rows - 1,
        left: area.left,
        right: area.right,
    };

    let number_cells = state.playlist.len().to_string().len().max(2);
    let base_column = area.left + 2 + i32::try_from(number_cells).unwrap_or(2) + 1;

    for row in 0..window.rows {
        let Ok(index) = usize::try_from(window.first + row) else {
            continue;
        };
        let Some(item) = state.playlist.get(index) else {
            break;
        };
        let selected = index == cursor;
        let playing = state.track.index == Some(index);
        let line = area.top + row;

        let text_role = if selected {
            ColorRole::Selected
        } else if playing {
            ColorRole::Accent
        } else {
            ColorRole::Normal
        };
        let side_role = if selected {
            ColorRole::SelectedDim
        } else {
            ColorRole::Dim
        };

        let mark = if selected {
            MARK_CURSOR
        } else if playing {
            MARK_PLAY
        } else {
            " "
        };
        let mark_role = if selected {
            ColorRole::Selected
        } else {
            ColorRole::Accent
        };
        canvas.put(line, area.left, mark, mark_role);
        canvas.put(
            line,
            area.left + 2,
            &pad_left(&(index + 1).to_string(), number_cells),
            side_role,
        );

        // Плашка источника стоит перед названием: по ней видно, откуда пункт,
        // даже когда исполнитель не влез.
        let mut text_column = base_column;
        if !item.badge.is_empty() && text_column + width(&item.badge) - 1 <= area.right {
            canvas.put(line, text_column, &item.badge, side_role);
            text_column += width(&item.badge) + 1;
        }

        // Справа — состояние загрузки; оно важнее исполнителя. [LRC] занимает
        // угол, если состояния нет.
        let mut right_tag = item.status.clone();
        if item.lrc {
            if !right_tag.is_empty() {
                right_tag.push(' ');
            }
            right_tag.push_str("[LRC]");
        }
        let right_cells = width(&right_tag);
        let text_right = area.right - if right_cells > 0 { right_cells + 1 } else { 0 };
        let text_cells = (text_right - text_column + 1).max(4);

        // Исполнитель дописывается, только когда влезает целиком: обрезанное
        // «(Arti» выглядит ошибкой, а не экономией места.
        let title_width = width(&item.title);
        let artist_fits =
            !item.artist.is_empty() && title_width + 2 + width(&item.artist) <= text_cells;
        if artist_fits {
            canvas.put(line, text_column, &item.title, text_role);
            let artist_column = text_column + title_width + 2;
            canvas.put(
                line,
                artist_column,
                &pad_cells(&item.artist, cells(text_right - artist_column + 1)),
                side_role,
            );
        } else {
            canvas.put(
                line,
                text_column,
                &pad_cells(&item.title, cells(text_cells)),
                text_role,
            );
        }
        if right_cells > 0 {
            canvas.put(
                line,
                area.right - right_cells + 1,
                &clip(&right_tag, cells(right_cells)),
                status_role(&item.status, side_role),
            );
        }
    }
}
