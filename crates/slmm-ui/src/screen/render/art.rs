//! Обложка: масштаб, центрирование, покадровое вращение и три тона.

use slmm_core::appearance::{ColorRole, art_frame_ms, scaled_art_size};
use slmm_core::art::{AsciiArt, art_shade};
use slmm_core::layout::Area;
use slmm_core::text::{center_cells, rune_width};

use super::{cells, width};
use crate::canvas::Canvas;
use crate::screen::state::{AppState, RenderCache};

/// Три тона обложки: тень, тело и блик. Тон берётся из яркости самого знака,
/// поэтому лесенка «░▒▓█» читается объёмом, а не плоской заливкой.
const ART_TONES: [ColorRole; 3] = [ColorRole::Dim, ColorRole::Normal, ColorRole::Bright];

fn tone_role(tone: i32) -> ColorRole {
    ART_TONES[usize::try_from(tone).unwrap_or(0).min(ART_TONES.len() - 1)]
}

pub(crate) fn render_art(
    canvas: &mut Canvas,
    art: &AsciiArt,
    area: &Area,
    cache: &mut RenderCache,
    state: &AppState,
    now_ms: i64,
) {
    if area.is_empty() || area.width() < 4 || area.height() < 2 {
        return;
    }

    // Обложка занимает долю панели: масштаб ниже 100 оставляет поля, выше —
    // выходит за край и обрезается. Кэш пересчитывается только при смене
    // размера, масштаба или числа кадров.
    let max_width = scaled_art_size(area.width(), state.art_scale).max(2);
    let max_height = scaled_art_size(area.height(), state.art_scale).max(1);
    let frame_count = usize::try_from(art.frame_count()).unwrap_or(0).max(1);
    if cache.art_width != max_width
        || cache.art_height != max_height
        || cache.art_scale != state.art_scale
        || cache.art_frames.len() != frame_count
    {
        cache.art_frames = (0..frame_count)
            .map(|index| art.stretched_frame(index, max_width, max_height))
            .collect();
        cache.art_width = max_width;
        cache.art_height = max_height;
        cache.art_scale = state.art_scale;
    }

    // Многокадровый арт крутится по часам запуска: частота кадров экрана не
    // влияет на скорость вращения, а `art_speed` — множитель к ней.
    let frame = if frame_count > 1 {
        let frame_ms = art_frame_ms(state.art_speed).max(1);
        usize::try_from(now_ms.max(0) / frame_ms).unwrap_or(0) % frame_count
    } else {
        0
    };
    let lines = &cache.art_frames[frame];
    if lines.is_empty() {
        canvas.put(
            area.top + area.height() / 2,
            area.left,
            &center_cells("NO COVER ART", cells(area.width())),
            ColorRole::Dim,
        );
        return;
    }

    let size = i32::try_from(lines.len()).unwrap_or(i32::MAX);
    let top = if state.center {
        area.top + ((area.height() - size) / 2).max(0)
    } else {
        area.top
    };
    for (offset, text) in lines.iter().enumerate() {
        let row = top + i32::try_from(offset).unwrap_or(i32::MAX);
        if row > area.bottom {
            break;
        }
        let indent = if state.center {
            ((area.width() - width(text)) / 2).max(0)
        } else {
            0
        };
        let mut cell = area.left + indent;

        // Прогон знаков одного тона — один вызов `put`; пустые клетки своего
        // цвета не требуют и только сдвигают колонку.
        let mut chars = text.chars().peekable();
        while let Some(code) = chars.next() {
            let tone = art_shade(code);
            let mut run_cells = rune_width(code).max(1);
            if tone < 0 {
                cell += run_cells;
                continue;
            }
            let mut run = String::from(code);
            while let Some(&next) = chars.peek() {
                if art_shade(next) != tone {
                    break;
                }
                run.push(next);
                run_cells += rune_width(next).max(1);
                chars.next();
            }
            canvas.put(row, cell, &run, tone_role(tone));
            cell += run_cells;
        }
    }
}
