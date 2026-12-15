//! Панели кадра и мелкие помощники рисования. Порт верхней половины `screen.cpp`.

pub(crate) mod art;
pub(crate) mod bars;
pub(crate) mod help;
pub(crate) mod lyrics;
pub(crate) mod queue;

use slmm_core::appearance::ColorRole;
use slmm_core::layout::{Area, LineGrid};
use slmm_core::text::{clip, text_width};

use crate::canvas::Canvas;

/// Один и тот же знак курсора в очереди и в тексте читается одинаково: «здесь».
pub(crate) const MARK_CURSOR: &str = "\u{25B8}"; // ▸
pub(crate) const MARK_PLAY: &str = "\u{266B}"; // ♫
pub(crate) const MARK_TEXT_CURSOR: &str = "\u{258C}"; // ▌

/// Ширина в клетках из знаковой арифметики компоновки: отрицательное — ноль.
pub(crate) fn cells(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

/// Ширина текста в клетках как `i32` для арифметики колонок.
pub(crate) fn width(text: &str) -> i32 {
    i32::try_from(text_width(text)).unwrap_or(i32::MAX)
}

/// Подпись, врезанная в линию рамки: пробелы по краям затирают черты, и надпись
/// становится частью линии.
pub(crate) fn put_tag(
    canvas: &mut Canvas,
    row: i32,
    column: i32,
    text: &str,
    role: ColorRole,
    cells_left: i32,
) {
    if cells_left <= 2 || text.is_empty() {
        return;
    }
    canvas.put(
        row,
        column,
        &clip(&format!(" {text} "), cells(cells_left)),
        role,
    );
}

/// Та же подпись, прижатая к правому краю линии. Место кончилось — молча
/// пропускаем: рамка важнее второстепенной надписи.
pub(crate) fn put_tag_right(
    canvas: &mut Canvas,
    row: i32,
    right_column: i32,
    text: &str,
    role: ColorRole,
    left_column: i32,
) {
    let label = format!(" {text} ");
    let column = right_column - width(&label) + 1;
    if column < left_column {
        return;
    }
    canvas.put(row, column, &label, role);
}

/// Текст, прижатый к правому краю отрезка в `cells_left` клеток.
pub(crate) fn pad_left(text: &str, cells_left: usize) -> String {
    let value = clip(text, cells_left);
    let padding = cells_left.saturating_sub(text_width(&value));
    let mut result = " ".repeat(padding);
    result.push_str(&value);
    result
}

/// Линии рисуются прогонами: клетка за клеткой — тысячи вызовов, а
/// непрерывный отрезок — один.
pub(crate) fn paint_grid(canvas: &mut Canvas, grid: &LineGrid, role: ColorRole) {
    let height = i32::try_from(grid.height()).unwrap_or(0);
    let grid_width = i32::try_from(grid.width()).unwrap_or(0);
    let mut run = String::new();
    for row in 1..=height {
        let mut run_column = 1;
        run.clear();
        for column in 1..=grid_width {
            match grid.glyph_at(row, column) {
                Some(glyph) => {
                    if run.is_empty() {
                        run_column = column;
                    }
                    run.push(glyph);
                }
                None => {
                    if !run.is_empty() {
                        canvas.put(row, run_column, &run, role);
                        run.clear();
                    }
                }
            }
        }
        if !run.is_empty() {
            canvas.put(row, run_column, &run, role);
        }
    }
}

/// Подсказка клавиши: клавиша и действие.
pub(crate) type KeyHint = (&'static str, &'static str);

/// Подсказки в строку, пока влезают целиком.
pub(crate) fn put_hints(canvas: &mut Canvas, area: &Area, hints: &[KeyHint]) {
    if area.is_empty() {
        return;
    }
    let mut column = area.left;
    for (key, action) in hints {
        let cost = width(key) + width(action) + 3;
        if column + cost - 1 > area.right {
            break;
        }
        canvas.put(area.top, column, key, ColorRole::Bright);
        column += width(key) + 1;
        canvas.put(area.top, column, action, ColorRole::Dim);
        column += width(action) + 2;
    }
}
