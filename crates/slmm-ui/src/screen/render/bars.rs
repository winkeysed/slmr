//! Транспорт: строка названия, часы, полоса прогресса и громкость.

use slmm_core::appearance::{BarStyle, ColorRole};
use slmm_core::layout::{Area, progress_bar, volume_bar};
use slmm_core::text::{clip, format_clock, to_upper_ascii};

use super::{MARK_PLAY, cells, put_tag_right, width};
use crate::canvas::Canvas;
use crate::screen::player::{PlayState, PlayerControl};
use crate::screen::state::{AppState, RenderCache};

/// Пока трек не выбран, на месте строки названия — ряд точек.
pub(crate) const NO_TRACK_DOTS: usize = 20;

pub(crate) fn state_role(state: PlayState) -> ColorRole {
    match state {
        PlayState::Playing => ColorRole::Good,
        PlayState::Paused => ColorRole::Accent,
        PlayState::Failed => ColorRole::Alert,
        PlayState::Finished => ColorRole::Bright,
        PlayState::Idle => ColorRole::Dim,
    }
}

/// Верхняя строка транспорта: что играет и где в очереди стоит.
pub(crate) fn render_track_line(canvas: &mut Canvas, state: &AppState, area: &Area) {
    if area.is_empty() {
        return;
    }
    let track = &state.track;
    let title = to_upper_ascii(&track.title);
    let counter_cells = if track.index.is_some() { 9 } else { 2 };
    if title.is_empty() {
        canvas.put(
            area.top,
            area.left,
            &".".repeat(NO_TRACK_DOTS),
            ColorRole::Dim,
        );
    } else {
        let rightmost = area.right - counter_cells;
        let mut title_column = area.left + 2;
        canvas.put(area.top, area.left, MARK_PLAY, ColorRole::Accent);
        if !track.badge.is_empty() && title_column + width(&track.badge) < rightmost {
            canvas.put(area.top, title_column, &track.badge, ColorRole::Dim);
            title_column += width(&track.badge) + 1;
        }
        let title_cells = (rightmost - title_column + 1).max(4);
        canvas.put(
            area.top,
            title_column,
            &clip(&title, cells(title_cells)),
            ColorRole::Bright,
        );
        let artist_column = title_column + width(&title).min(title_cells) + 2;
        if !track.artist.is_empty() && rightmost - artist_column + 1 >= width(&track.artist) {
            canvas.put(
                area.top,
                artist_column,
                &clip(&track.artist, cells(rightmost - artist_column + 1)),
                ColorRole::Dim,
            );
        }
    }
    if let Some(index) = track.index.filter(|_| track.count > 0) {
        let counter = format!("{}/{}", index + 1, track.count);
        put_tag_right(
            canvas,
            area.top,
            area.right,
            &counter,
            ColorRole::Frame,
            area.left + 2,
        );
    }
}

/// Нижняя строка: часы, полоса прогресса, остаток и громкость. Обе полосы
/// двухцветные. `position` приходит из общего замера кадра: часы, полоса и
/// подсветка строки считаются по одному числу.
pub(crate) fn render_bars(
    canvas: &mut Canvas,
    player: &dyn PlayerControl,
    area: &Area,
    cache: &mut RenderCache,
    style: BarStyle,
    position: i64,
) {
    cache.seek_area = Area::EMPTY;
    cache.volume_area = Area::EMPTY;
    if area.is_empty() {
        return;
    }

    let duration = player.duration();
    let area_width = area.width();
    let muted = player.muted();

    let head = format!(
        "{} / {}",
        format_clock(position),
        if duration > 0 {
            format_clock(duration)
        } else {
            "--:--".to_string()
        }
    );
    let tail = if duration > 0 {
        format!("-{}", format_clock((duration - position).max(0)))
    } else {
        "-".to_string()
    };
    let volume_label = if muted { "MUTE" } else { "VOL" };
    let volume_value = format!("{}%", player.effective_volume() / 10);

    let volume_cells = if area_width >= 104 {
        12
    } else if area_width >= 88 {
        8
    } else {
        0
    };
    let volume_block = width(volume_label)
        + 1
        + if volume_cells > 0 {
            volume_cells + 1
        } else {
            0
        }
        + width(&volume_value);
    let mut seek_cells = area_width - width(&head) - width(&tail) - volume_block - 8;
    if seek_cells < 6 {
        seek_cells = 0; // полосе нет места: остаются часы и проценты громкости
    } else {
        seek_cells = seek_cells.min(96); // на широком окне растягивать полосу незачем
    }

    canvas.put(area.top, area.left, &head, ColorRole::Normal);
    let mut column = area.left + width(&head) + 2;

    if seek_cells > 0 {
        let seek = progress_bar(position, duration, cells(seek_cells), style);
        canvas.put(area.top, column, &seek.filled, ColorRole::Accent);
        canvas.put(
            area.top,
            column + width(&seek.filled),
            &seek.empty,
            ColorRole::Dim,
        );
        cache.seek_area = Area {
            top: area.top,
            bottom: area.top,
            left: column,
            right: column + seek_cells - 1,
        };
        column += seek_cells + 2;
    }
    canvas.put(area.top, column, &tail, ColorRole::Dim);

    let volume_role = if muted {
        ColorRole::Alert
    } else {
        ColorRole::Good
    };
    let volume_column = area.right - volume_block + 1;
    canvas.put(area.top, volume_column, volume_label, ColorRole::Dim);
    let mut cursor = volume_column + width(volume_label) + 1;
    if volume_cells > 0 {
        let level = if muted { 0 } else { player.effective_volume() };
        let volume = volume_bar(level, cells(volume_cells), style);
        canvas.put(area.top, cursor, &volume.filled, volume_role);
        canvas.put(
            area.top,
            cursor + width(&volume.filled),
            &volume.empty,
            ColorRole::Dim,
        );
        cache.volume_area = Area {
            top: area.top,
            bottom: area.top,
            left: cursor,
            right: cursor + volume_cells - 1,
        };
        cursor += volume_cells + 1;
    }
    canvas.put(area.top, cursor, &volume_value, volume_role);
}
