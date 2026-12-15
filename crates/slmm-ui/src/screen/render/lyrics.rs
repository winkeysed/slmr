//! Текст: окно строк вокруг активной, метки времени, редактор и плавная смена.

use slmm_core::appearance::ColorRole;
use slmm_core::layout::Area;
use slmm_core::lyrics::{LyricLine, active_lyric_index, effective_lyric_time, visible_lyric_range};
use slmm_core::text::{clip, format_clock, wrap};

use super::{MARK_CURSOR, cells, pad_left, width};
use crate::canvas::Canvas;
use crate::screen::state::{AppState, RenderCache};

/// Насколько клеток может сдвинуться текст при смене строки и за сколько
/// миллисекунд сдвиг догорает.
pub(crate) const MAX_LYRIC_SHIFT: i32 = 3;
pub(crate) const LYRIC_SHIFT_MS: i64 = 160;

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_lyrics(
    canvas: &mut Canvas,
    lines: &[LyricLine],
    area: &Area,
    state: &AppState,
    cache: &mut RenderCache,
    position: i64,
    lyrics_exist: bool,
    now_ms: i64,
) {
    if area.is_empty() || area.width() < 12 {
        return;
    }
    let area_cells = cells(area.width());

    if lines.is_empty() {
        let middle = area.top + area.height() / 2;
        let headline = if lyrics_exist {
            "No synchronized lines in the lyrics file"
        } else {
            "Lyrics file not found"
        };
        canvas.put(
            middle,
            area.left,
            &clip(headline, area_cells),
            ColorRole::Bright,
        );
        canvas.put(
            middle + 2,
            area.left,
            &clip("Add lines like [00:12.34]Lyric text", area_cells),
            ColorRole::Dim,
        );
        canvas.put(
            middle + 3,
            area.left,
            &clip("E opens the timing editor", area_cells),
            ColorRole::Dim,
        );
        return;
    }

    let total = lines.len();
    let active = active_lyric_index(lines, position, state.lyrics_offset).unwrap_or(0);
    let edit_index = state.edit_index.min(total - 1);
    // Метка времени есть не в каждом окне: на узкой колонке важнее сам текст.
    let with_times = area.width() >= 44;
    let text_column = area.left + if with_times { 12 } else { 2 };
    let text_cells = cells((area.right - text_column + 1).max(8));

    // Окно строк не бывает больше панели: иначе половина окна уезжала бы за
    // нижнюю рамку. Двойной шаг — только когда для него хватает места.
    let wanted = state
        .visible_lines
        .min(cells(area.height()))
        .clamp(1, total);
    let range = visible_lyric_range(active, wanted, total);
    let Some(last) = range.last else {
        return;
    };
    let count = i32::try_from(range.count()).unwrap_or(i32::MAX);
    let step: i32 = if count * 2 <= area.height() { 2 } else { 1 };

    // Плавная смена строк: на переходе текст получает сдвиг и догоняет новое
    // место за доли секунды. Меняется только область текста.
    if cache.lyric_active != Some(active) {
        // Сдвиг — только для соседней строки. Перемотка прыгает через десятки
        // строк: доезжать некуда, текст встаёт на новое место сразу, иначе
        // подсветка ползёт от старого места и врёт о том, что звучит.
        let jump = match cache.lyric_active {
            Some(previous) if previous + 1 == active => 1,
            Some(previous) if active + 1 == previous => -1,
            _ => 0,
        };
        if jump != 0 {
            cache.lyric_shift = (jump * step).clamp(-MAX_LYRIC_SHIFT, MAX_LYRIC_SHIFT);
            cache.lyric_shift_end = now_ms + LYRIC_SHIFT_MS;
        } else {
            cache.lyric_shift = 0;
        }
        cache.lyric_active = Some(active);
    }
    let mut shift = 0;
    if cache.lyric_shift != 0 {
        let left = cache.lyric_shift_end - now_ms;
        if left <= 0 {
            cache.lyric_shift = 0;
        } else {
            let scaled = f64::from(cache.lyric_shift) * left as f64 / LYRIC_SHIFT_MS as f64;
            shift = scaled.round() as i32;
        }
    }

    let block = (count - 1) * step;
    let start = area.top + ((area.height() - block) / 2).max(0) + shift;

    for (offset, index) in (range.first..=last).enumerate() {
        let row = start + i32::try_from(offset).unwrap_or(i32::MAX) * step;
        if row < area.top {
            continue;
        }
        if row > area.bottom {
            break;
        }
        let line = &lines[index];
        let current = index == active;
        let editing = state.edit_mode && index == edit_index;

        let mark_role = if editing {
            ColorRole::Accent
        } else if current {
            ColorRole::Bright
        } else {
            ColorRole::Dim
        };
        let mark = if current || editing { MARK_CURSOR } else { " " };
        canvas.put(row, area.left, mark, mark_role);

        if with_times {
            let stamp = format!(
                "[{}]",
                format_clock(effective_lyric_time(line, state.lyrics_offset))
            );
            let stamp_role = if current {
                ColorRole::Frame
            } else {
                ColorRole::Dim
            };
            canvas.put(row, area.left + 2, &pad_left(&stamp, 9), stamp_role);
        }

        let text_role = if editing {
            ColorRole::Accent
        } else if current {
            ColorRole::Bright
        } else if index < active {
            ColorRole::Dim
        } else {
            ColorRole::Normal
        };
        let text = if line.text.is_empty() {
            "..."
        } else {
            line.text.as_str()
        };
        let max_lines = if current && step == 2 { 2 } else { 1 };
        for (part, piece) in wrap(text, text_cells, max_lines).iter().enumerate() {
            let part_row = row + i32::try_from(part).unwrap_or(i32::MAX);
            if part_row > area.bottom {
                break;
            }
            // По центру сдвигается сама строка, метка и время остаются у левого
            // края: иначе колонка времени гуляла бы вместе с текстом.
            let indent = if state.center {
                ((i32::try_from(text_cells).unwrap_or(0) - width(piece)) / 2).max(0)
            } else {
                0
            };
            canvas.put(part_row, text_column + indent, piece, text_role);
        }
    }
}
