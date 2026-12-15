//! Экран добавления: ссылка или запрос, предпросмотр, потом добавление.

use slmm_core::appearance::ColorRole;
use slmm_core::layout::Area;
use slmm_core::text::clip;

use super::{
    KEY_BACKSPACE, KEY_ENTER, preview_line, render_filter_line, render_input_line, render_title,
};
use crate::canvas::Canvas;
use crate::screen::input::{KeyPress, append_typed, drop_last_rune};
use crate::screen::render::cells;
use crate::screen::state::{AppState, ScreenAction};

/// Предпросмотр устарел: поменялись строка ввода, фильтр или экран.
pub(crate) fn reset_preview(state: &mut AppState) {
    state.add_preview_ready = false;
    state.add_preview.clear();
    state.add_error.clear();
}

pub(crate) fn handle_key(state: &mut AppState, press: &KeyPress) {
    match press.code {
        KEY_BACKSPACE => {
            drop_last_rune(&mut state.input);
            reset_preview(state);
        }
        KEY_ENTER => {
            // Первый Enter показывает, что будет добавлено; второй на той же строке
            // добавляет.
            if state.add_preview_ready && state.add_preview_query == state.input {
                state.request(ScreenAction::AddConfirm);
            } else {
                state.request(ScreenAction::AddSubmit);
            }
        }
        code if code >= 32 => {
            // Ссылки — ASCII: на русской раскладке буква берётся по позиции клавиши.
            let before = state.input.len();
            append_typed(&mut state.input, press, false);
            if state.input.len() != before {
                reset_preview(state);
            }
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
    let line_cells = cells(cells_left);
    render_title(canvas, area, "ADD TRACK");
    render_filter_line(canvas, row + 1, column, cells_left, state.source_filter);

    canvas.put(
        row + 3,
        column,
        "Paste a link or type a query:",
        ColorRole::Dim,
    );
    if state.add_busy {
        canvas.put(
            row + 4,
            column,
            &clip(&format!("> {}  ...", state.input), line_cells),
            ColorRole::Bright,
        );
        canvas.put(row + 5, column, "Resolving metadata...", ColorRole::Accent);
        return;
    }
    render_input_line(canvas, row + 4, column, cells_left, &state.input);

    let mut line = row + 6;
    if !state.add_error.is_empty() {
        canvas.put(
            line,
            column,
            &clip(&state.add_error, line_cells),
            ColorRole::Alert,
        );
        line += 2;
    }
    if state.add_preview_ready && !state.add_preview.is_empty() {
        if let [single] = state.add_preview.as_slice() {
            canvas.put(
                line,
                column,
                &clip(&preview_line(single), line_cells),
                ColorRole::Bright,
            );
        } else {
            let header = format!("Playlist: {} tracks", state.add_preview.len());
            canvas.put(line, column, &clip(&header, line_cells), ColorRole::Bright);
            for (offset, track) in (1..).zip(state.add_preview.iter()) {
                if line + offset > area.bottom - 2 {
                    break;
                }
                canvas.put(
                    line + offset,
                    column,
                    &clip(&preview_line(track), line_cells),
                    ColorRole::Normal,
                );
            }
        }
        if line < area.bottom - 1 {
            canvas.put(
                area.bottom - 1,
                column,
                "ENTER adds to the queue, ESC closes",
                ColorRole::Dim,
            );
        }
    } else if state.add_error.is_empty() {
        canvas.put(
            line,
            column,
            "ENTER resolves the link and shows the metadata first.",
            ColorRole::Dim,
        );
    }
}
