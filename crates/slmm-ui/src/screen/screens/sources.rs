//! Экран источников: LRCLIB, прокси, кэш и проверка сети.

use slmm_core::appearance::ColorRole;
use slmm_core::keys::{KEY_DOWN, KEY_LEFT, KEY_RIGHT, KEY_UP};
use slmm_core::layout::{Area, list_window};
use slmm_core::text::clip;

use super::{KEY_BACKSPACE, KEY_ENTER, KEY_ESCAPE, render_title};
use crate::canvas::Canvas;
use crate::screen::input::{KeyPress, append_typed, drop_last_rune};
use crate::screen::render::{MARK_CURSOR, MARK_TEXT_CURSOR, cells};
use crate::screen::state::{
    AppState, RenderCache, SOURCES_ROW_COUNT, ScreenAction, SourcesAction, SourcesForm,
};

/// Строки формы по порядку.
pub(crate) const ROW_LRCLIB: usize = 0;
pub(crate) const ROW_PROXY: usize = 1;
pub(crate) const ROW_WARP: usize = 2;
pub(crate) const ROW_CACHE_LIMIT: usize = 3;
pub(crate) const ROW_CLEAR_CACHE: usize = 4;
pub(crate) const ROW_NET_CHECK: usize = 5;

/// Пределы кэша в мегабайтах; 0 — без ограничения.
pub(crate) const CACHE_LIMITS_MB: [i32; 7] = [0, 100, 500, 1000, 2000, 5000, 10000];

/// Следующий предел кэша без перехода по кругу. Незнакомое значение
/// из настроек считается нулём, как в C++.
pub(crate) fn step_cache_limit(form: &mut SourcesForm, direction: i32) {
    let index = CACHE_LIMITS_MB
        .iter()
        .position(|&limit| limit == form.cache_limit_mb)
        .unwrap_or(0);
    let next = if direction > 0 {
        (index + 1).min(CACHE_LIMITS_MB.len() - 1)
    } else {
        index.saturating_sub(1)
    };
    form.cache_limit_mb = CACHE_LIMITS_MB[next];
}

fn editable(row: usize) -> bool {
    row == ROW_PROXY
}

/// Редактор поля прокси: Esc отменяет, Enter применяет.
pub(crate) fn handle_editing(state: &mut AppState, press: &KeyPress) {
    match press.code {
        KEY_ESCAPE => {
            state.sources.editing = false;
            state.sources.buffer.clear();
            state.notice = "Editing cancelled".to_string();
        }
        KEY_ENTER => {
            let value = std::mem::take(&mut state.sources.buffer);
            if state.sources.row == ROW_PROXY {
                state.sources.proxy = value;
            }
            state.sources.editing = false;
            state.request(ScreenAction::ApplySources);
            state.notice = "Sources updated".to_string();
        }
        KEY_BACKSPACE => drop_last_rune(&mut state.sources.buffer),
        // прокси — ASCII: на русской раскладке буквы берутся по позиции
        // клавиши, иначе в настройки попадёт кириллица.
        code if code >= 32 => append_typed(&mut state.sources.buffer, press, false),
        _ => {}
    }
}

pub(crate) fn handle_key(state: &mut AppState, press: &KeyPress) {
    match press.code {
        KEY_UP => state.sources.row = state.sources.row.saturating_sub(1),
        KEY_DOWN => state.sources.row = (state.sources.row + 1).min(SOURCES_ROW_COUNT - 1),
        KEY_LEFT | KEY_RIGHT => {
            if state.sources.row == ROW_CACHE_LIMIT {
                let direction = if press.code == KEY_RIGHT { 1 } else { -1 };
                step_cache_limit(&mut state.sources, direction);
                state.request(ScreenAction::ApplySources);
            }
        }
        code if code == KEY_ENTER || code == i32::from(b' ') => activate_row(state),
        _ => {}
    }
}

fn activate_row(state: &mut AppState) {
    let row = state.sources.row;
    match row {
        ROW_PROXY => {
            state.sources.editing = true;
            state.sources.buffer = state.sources.proxy.clone();
        }
        ROW_LRCLIB => {
            state.sources.lrclib_enabled = !state.sources.lrclib_enabled;
            state.request(ScreenAction::ApplySources);
        }
        ROW_WARP => state.request(ScreenAction::Sources(SourcesAction::WarpPreset)),
        ROW_CACHE_LIMIT => {
            step_cache_limit(&mut state.sources, 1);
            state.request(ScreenAction::ApplySources);
        }
        ROW_CLEAR_CACHE => state.request(ScreenAction::Sources(SourcesAction::ClearCache)),
        ROW_NET_CHECK => state.request(ScreenAction::Sources(SourcesAction::NetCheck)),
        _ => {}
    }
}

fn on_off(value: bool) -> String {
    let text = if value { "on" } else { "off" };
    text.to_string()
}

/// Подписи и значения строк формы.
fn rows(form: &SourcesForm) -> [(&'static str, String); SOURCES_ROW_COUNT] {
    let or = |value: &str, empty: &str| {
        if value.is_empty() {
            empty.to_string()
        } else {
            value.to_string()
        }
    };
    let limit = if form.cache_limit_mb == 0 {
        "unlimited".to_string()
    } else {
        format!("{} MB", form.cache_limit_mb)
    };
    [
        ("LRCLIB lyrics", on_off(form.lrclib_enabled)),
        ("Proxy", or(&form.proxy, "direct")),
        ("WARP local proxy", "ENTER".to_string()),
        ("Cache limit", limit),
        ("Clear cache", "ENTER".to_string()),
        ("Network check", "ENTER".to_string()),
    ]
}

pub(crate) fn render(canvas: &mut Canvas, state: &AppState, area: &Area, cache: &mut RenderCache) {
    if area.is_empty() {
        return;
    }
    let form = &state.sources;
    let column = area.left + 1;
    let cells_left = (area.width() - 2).max(12);
    render_title(canvas, area, "SOURCES");

    let rows = rows(form);
    let row_count = i32::try_from(SOURCES_ROW_COUNT).unwrap_or(0);
    let top = area.top + 1;
    let visible_rows = row_count.min(area.height() - 6).max(1);
    let selected = form.row.min(SOURCES_ROW_COUNT - 1);
    let window = list_window(
        i32::try_from(selected).unwrap_or(0),
        row_count,
        visible_rows,
        cache.sources_first,
    );
    cache.sources_first = window.first;

    for offset in 0..window.rows {
        let Ok(index) = usize::try_from(window.first + offset) else {
            continue;
        };
        let Some((label, value)) = rows.get(index) else {
            break;
        };
        let line = top + offset;
        let active = index == selected;
        let (mark, mark_role, label_role, value_role) = if active {
            (
                MARK_CURSOR,
                ColorRole::Selected,
                ColorRole::Selected,
                ColorRole::SelectedDim,
            )
        } else {
            (" ", ColorRole::Dim, ColorRole::Normal, ColorRole::Dim)
        };
        canvas.put(line, column, mark, mark_role);
        canvas.put(
            line,
            column + 2,
            &clip(label, cells(cells_left / 2)),
            label_role,
        );
        let value_column = column + (cells_left / 2 + 2).max(18);
        let editing = active && form.editing;
        let shown = if editing && editable(index) {
            format!("{}{MARK_TEXT_CURSOR}", form.buffer)
        } else {
            value.clone()
        };
        if value_column <= area.right {
            canvas.put(
                line,
                value_column,
                &clip(&shown, cells(area.right - value_column + 1)),
                if editing {
                    ColorRole::Accent
                } else {
                    value_role
                },
            );
        }
    }

    let hint_row = (area.bottom - 3).min(top + window.rows);
    if hint_row >= top + window.rows {
        canvas.put(
            hint_row,
            column,
            "SPACE toggles, ENTER edits, LEFT/RIGHT changes the limit",
            ColorRole::Dim,
        );
    }
    // Отчёт проверки сети — под формой, столько строк, сколько влезает.
    let report = state.sources_report.trim_end_matches('\n');
    if report.is_empty() {
        return;
    }
    for (offset, text) in (1..).zip(report.split('\n')) {
        let line = hint_row + offset;
        if line > area.bottom {
            break;
        }
        canvas.put(
            line,
            column,
            &clip(text, cells(cells_left)),
            ColorRole::Normal,
        );
    }
}
