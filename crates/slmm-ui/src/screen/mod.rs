//! Экран плеера: компоновка кадра, клавиатура и мышь. Порт `ui/screen.cpp`.
//!
//! Раскладка по `reRust.md` §5.6: состояние — [`state`], панели — `render`,
//! экраны S8 — `screens`, ввод — [`input`]. Файлов, сети и настроек экран не
//! касается: данные приходят в [`AppState`], просьбы уходят в очередь
//! [`ScreenAction`], которую `main` разбирает после кадра.

pub mod input;
pub mod player;
pub mod state;

pub(crate) mod render;
pub(crate) mod screens;

#[cfg(test)]
mod tests;

use slmm_core::appearance::{
    ColorRole, LayoutMode, next_art_scale, next_art_speed, next_theme_index, theme_title,
};
use slmm_core::art::AsciiArt;
use slmm_core::keys::{
    KEY_DOWN, KEY_END, KEY_HOME, KEY_LEFT, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_RIGHT, KEY_UP,
};
use slmm_core::layout::{
    Area, LayoutInput, MIN_LAYOUT_HEIGHT, MIN_LAYOUT_WIDTH, inside, layout_lines, make_layout,
};
use slmm_core::lyrics::{
    LYRIC_OFFSET_FAST_STEP_MS, LYRIC_OFFSET_STEP_MS, LyricLine, Lyrics, LyricsMode,
    active_lyric_index, clamp_visible_lyric_lines, format_lyric_offset, lyrics_mode_label,
    next_lyrics_mode, set_lyric_time, shift_lyric_offset,
};
use slmm_core::playback::{next_seek_step, percent_position};
use slmm_core::text::{clip, format_clock, to_upper_ascii};
use slmm_core::tracks::advance_index;

use crate::canvas::Canvas;

pub use input::{InputBatch, KEY_TEXT, KeyPress, MouseClick, read_input};
pub use player::{PlayState, PlayerControl};
pub use state::{
    AppState, Focus, PlaylistItem, RenderCache, SOURCES_ROW_COUNT, Screen, ScreenAction, SearchHit,
    SourcesAction, SourcesForm, TrackView,
};

use render::{cells, paint_grid, put_tag, put_tag_right, width};
use screens::{KEY_BACKSPACE, KEY_ENTER, KEY_ESCAPE};

/// Шаг громкости клавишами и колесом: 5 % из 1000.
pub const VOLUME_STEP: i32 = 50;
const KEY_TAB: i32 = 9;

fn is_key(code: i32, letter: u8) -> bool {
    code == i32::from(letter.to_ascii_lowercase()) || code == i32::from(letter.to_ascii_uppercase())
}

/// Собирает кадр в заднем буфере `canvas` (его уже очистил `Canvas::begin`).
/// `now_ms` — миллисекунды от запуска: по ним крутится обложка и двигается
/// плавная смена строк.
#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &mut Canvas,
    player: &mut dyn PlayerControl,
    art: &AsciiArt,
    lyrics: &[LyricLine],
    lyrics_exist: bool,
    cache: &mut RenderCache,
    state: &AppState,
    now_ms: i64,
) {
    let canvas_width = i32::try_from(canvas.width()).unwrap_or(i32::MAX);
    let canvas_height = i32::try_from(canvas.height()).unwrap_or(i32::MAX);

    if canvas_width < MIN_LAYOUT_WIDTH || canvas_height < MIN_LAYOUT_HEIGHT {
        cache.art_area = Area::EMPTY;
        cache.playlist_area = Area::EMPTY;
        cache.seek_area = Area::EMPTY;
        cache.volume_area = Area::EMPTY;
        canvas.put(
            2,
            2,
            "Increase the terminal window to at least 72x22.",
            ColorRole::Bright,
        );
        canvas.put(4, 2, "Q - quit", ColorRole::Dim);
        return;
    }

    let overlay = state.screen != Screen::Player;
    let plain = state.help_mode || overlay;
    let show_lyrics = !plain && state.lyrics_mode != LyricsMode::Hidden;
    let show_art = !plain && state.lyrics_mode != LyricsMode::OnlyLyrics;
    // Один замер на кадр: часы, полоса и подсветка строки считаются по одному числу.
    let position = player.position();
    let play_state = player.state();

    let layout = make_layout(&LayoutInput {
        width: canvas_width,
        height: canvas_height,
        show_art,
        show_lyrics,
        // В справке и на экранах S8 левой колонки нет: всё окно отдаётся содержимому.
        track_count: if plain {
            0
        } else {
            i32::try_from(state.playlist.len()).unwrap_or(i32::MAX)
        },
        mode: if plain {
            LayoutMode::Normal
        } else {
            state.layout_mode
        },
    });

    cache.grid.resize(canvas_width, canvas_height);
    layout_lines(&layout, &mut cache.grid);
    paint_grid(canvas, &cache.grid, ColorRole::Frame);

    let frame = layout.frame;
    let mode_text = play_state.label();
    put_tag(
        canvas,
        frame.top,
        frame.left + 1,
        "SLMM",
        ColorRole::Bright,
        if layout.split > 0 {
            layout.split - 3
        } else {
            frame.width() - 4
        },
    );
    put_tag_right(
        canvas,
        frame.top,
        frame.right - 1,
        mode_text,
        render::bars::state_role(play_state),
        if layout.split > 0 {
            layout.split + 1
        } else {
            frame.left + 2
        },
    );

    // В компактном режиме строки названия нет: название врезается в рамку рядом
    // с логотипом, правее остаются состояние и заголовок панели.
    if layout.title_line.is_empty() && !plain {
        let title = to_upper_ascii(&state.track.title);
        let left_edge = frame.left + 1 + width(" SLMM ") + 1;
        let right_edge = if layout.split > 0 {
            layout.split - 1
        } else {
            frame.right
        } - width(mode_text)
            - 3;
        if !title.is_empty() && right_edge > left_edge {
            put_tag(
                canvas,
                frame.top,
                left_edge,
                &clip(&title, cells(right_edge - left_edge + 1)),
                ColorRole::Bright,
                right_edge - left_edge + 2,
            );
        }
    }

    if layout.split > 0 && show_lyrics {
        let title = if state.edit_mode {
            let total = lyrics.len();
            format!("TIMING EDIT {}/{total}", (state.edit_index + 1).min(total))
        } else if state.lyrics_offset != 0 {
            format!("OFFSET {}", format_lyric_offset(state.lyrics_offset))
        } else if state.lyrics_mode != LyricsMode::Normal {
            lyrics_mode_label(state.lyrics_mode).to_string()
        } else {
            "TEXT".to_string()
        };
        let role = if state.edit_mode {
            ColorRole::Accent
        } else {
            ColorRole::Frame
        };
        put_tag(
            canvas,
            frame.top,
            layout.split + 1,
            &title,
            role,
            frame.width() - layout.split - width(mode_text) - 8,
        );
    }

    if layout.playlist_row > 0 {
        let cursor = state.queue_cursor().unwrap_or(0);
        let title = format!("QUEUE {}/{}", cursor + 1, state.playlist.len());
        let role = if state.focus == Focus::Playlist {
            ColorRole::Accent
        } else {
            ColorRole::Frame
        };
        put_tag(
            canvas,
            layout.playlist_row,
            frame.left + 1,
            &title,
            role,
            layout.split - 2,
        );
    }

    // Флаги режима — на разделителе над транспортом: в самих строках остаётся
    // ровно место на название и полосы.
    let mut flags = format!("STEP {}s", state.seek_step_ms / 1000);
    if player.looped() {
        flags.push_str("   REPEAT");
    }
    if player.muted() {
        flags.push_str("   MUTED");
    }
    if player.demo() {
        flags.push_str("   DEMO TIMER");
    }
    if state.lyrics_mode != LyricsMode::Normal {
        flags.push_str("   ");
        flags.push_str(lyrics_mode_label(state.lyrics_mode));
    }
    let flags_role = if player.muted() {
        ColorRole::Alert
    } else {
        ColorRole::Frame
    };
    put_tag(
        canvas,
        layout.divider_row,
        frame.left + 1,
        &flags,
        flags_role,
        frame.width() - 4,
    );

    if state.help_mode {
        cache.art_area = Area::EMPTY;
        cache.playlist_area = Area::EMPTY;
        render::help::render_help(canvas, &layout.body, state);
    } else if overlay {
        cache.art_area = Area::EMPTY;
        cache.playlist_area = Area::EMPTY;
        screens::render_screen(canvas, state, &layout.body, cache);
    } else {
        cache.art_area = if show_art && layout.show_playlist {
            layout.art
        } else {
            Area::EMPTY
        };
        if show_art {
            render::art::render_art(canvas, art, &layout.art, cache, state, now_ms);
        }
        if layout.show_playlist {
            render::queue::render_playlist(canvas, state, &layout.playlist, cache);
        } else {
            cache.playlist_area = Area::EMPTY;
        }
        if show_lyrics {
            render::lyrics::render_lyrics(
                canvas,
                lyrics,
                &layout.right,
                state,
                cache,
                position,
                lyrics_exist,
                now_ms,
            );
        }
    }

    let bars_row = Area {
        top: layout.transport.bottom,
        bottom: layout.transport.bottom,
        left: layout.transport.left,
        right: layout.transport.right,
    };
    if !layout.title_line.is_empty() {
        render::bars::render_track_line(canvas, state, &layout.title_line);
    }
    render::bars::render_bars(canvas, player, &bars_row, cache, state.bar_style, position);
    render::help::render_footer(canvas, state, &layout.footer);

    let message = player.message();
    let (status, role) = if message.is_empty() {
        (state.notice.as_str(), ColorRole::Accent)
    } else {
        (message.as_str(), ColorRole::Alert)
    };
    if !status.is_empty() {
        canvas.put(
            layout.status_row,
            2,
            &clip(status, cells(canvas_width - 2)),
            role,
        );
    }
}

/// Читает ввод консоли и разбирает его. Нет консольного ввода — плеером
/// нельзя ни пользоваться, ни остановить его, поэтому `running` гаснет.
pub fn handle_key(
    player: &mut dyn PlayerControl,
    state: &mut AppState,
    lyrics: &mut Lyrics,
    cache: &RenderCache,
) {
    match read_input() {
        Some(input) => handle_input(player, state, lyrics, cache, &input),
        None => state.running = false,
    }
}

fn set_offset(state: &mut AppState, delta: i64) {
    state.lyrics_offset = shift_lyric_offset(state.lyrics_offset, delta);
    state.request(ScreenAction::SaveSettings);
    state.notice = format!("Lyrics offset {}", format_lyric_offset(state.lyrics_offset));
}

fn settings_changed(state: &mut AppState, notice: String) {
    state.request(ScreenAction::SaveSettings);
    state.notice = notice;
}

fn move_cursor(state: &mut AppState, delta: i32) {
    let count = state.playlist.len();
    if count == 0 {
        state.focus = Focus::Player;
        state.notice = "The queue is empty".to_string();
        return;
    }
    let current = state
        .cursor
        .or(state.track.index)
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1);
    let next = advance_index(current, i32::try_from(count).unwrap_or(i32::MAX), delta);
    let next = usize::try_from(next).unwrap_or(0).min(count - 1);
    state.cursor = Some(next);
    state.notice = format!("Queue: {}", state.playlist[next].title);
}

fn request_play(state: &mut AppState, index: Option<usize>) {
    match index.filter(|&index| index < state.playlist.len()) {
        Some(index) => {
            state.cursor = Some(index);
            state.request(ScreenAction::Play(index));
        }
        None => {
            state.notice = if state.playlist.is_empty() {
                "The queue is empty"
            } else {
                "Nothing selected in the queue"
            }
            .to_string();
        }
    }
}

fn volume_notice(player: &dyn PlayerControl) -> String {
    format!("Volume {}%", player.volume() / 10)
}

/// Клики и колесо бьются по клеткам последнего кадра.
fn handle_click(
    player: &mut dyn PlayerControl,
    state: &mut AppState,
    cache: &RenderCache,
    click: &MouseClick,
) {
    if state.help_mode {
        state.help_mode = false;
        return;
    }
    if click.wheel != 0 {
        if state.focus == Focus::Playlist || inside(&cache.playlist_area, click.row, click.column) {
            move_cursor(state, if click.wheel > 0 { -1 } else { 1 });
        } else {
            player.change_volume(if click.wheel > 0 {
                VOLUME_STEP
            } else {
                -VOLUME_STEP
            });
            state.notice = volume_notice(player);
        }
        return;
    }
    if inside(&cache.playlist_area, click.row, click.column) {
        state.focus = Focus::Playlist;
        let index = cache.playlist_first + (click.row - cache.playlist_area.top);
        request_play(state, usize::try_from(index).ok());
        return;
    }
    if inside(&cache.seek_area, click.row, click.column) {
        let duration = player.duration();
        if duration > 0 {
            let tenth =
                (click.column - cache.seek_area.left + 1) * 10 / cache.seek_area.width().max(1);
            player.seek(percent_position(duration, tenth));
            state.notice = format!("Seek to {}%", tenth * 10);
        }
        return;
    }
    if inside(&cache.volume_area, click.row, click.column) {
        let per_mille =
            (click.column - cache.volume_area.left + 1) * 1000 / cache.volume_area.width().max(1);
        player.set_volume(per_mille.clamp(0, 1000));
        state.notice = volume_notice(player);
        return;
    }
    if inside(&cache.art_area, click.row, click.column) {
        player.toggle_pause();
        state.notice = if player.paused() { "Paused" } else { "Playing" }.to_string();
    }
}

/// Редактор таймкодов перехватывает только свои клавиши: пробел ставит метку,
/// Esc закрывает редактор, а не программу. `true` — клавиша разобрана.
fn handle_editor_key(
    player: &mut dyn PlayerControl,
    state: &mut AppState,
    lyrics: &mut Lyrics,
    key: i32,
) -> bool {
    let total = lyrics.lines.len();
    if key == KEY_ESCAPE || is_key(key, b'e') {
        state.edit_mode = false;
        state.notice = if state.lyrics_dirty {
            "Timing editor closed, changes are not saved"
        } else {
            "Timing editor closed"
        }
        .to_string();
        return true;
    }
    if key == i32::from(b' ') {
        if state.edit_index >= total {
            state.notice = "All lines are stamped, S saves".to_string();
            return true;
        }
        let mut time = player.position() - state.lyrics_offset;
        if state.edit_index > 0 {
            // Монотонные метки: строка не может начаться раньше предыдущей.
            time = time.max(lyrics.lines[state.edit_index - 1].time + 1);
        }
        let index = set_lyric_time(&mut lyrics.lines, state.edit_index, time);
        state.edit_index = index + 1;
        state.lyrics_dirty = true;
        state.notice = format!(
            "Stamped line {}/{total} at {}",
            index + 1,
            format_clock(lyrics.lines[index].time)
        );
        return true;
    }
    if is_key(key, b's') {
        if state.lyrics_dirty {
            state.request(ScreenAction::SaveLyrics);
            state.notice = "Saving lyrics...".to_string();
        } else {
            state.notice = "No timing changes to save".to_string();
        }
        return true;
    }
    if key == KEY_BACKSPACE {
        state.edit_index = state.edit_index.saturating_sub(1);
        state.notice = format!("Line {}/{total}", state.edit_index + 1);
        return true;
    }
    false
}

/// Стрелки, PgUp/PgDn, Home/End и Enter в фокусе очереди. `true` — клавиша разобрана.
fn handle_queue_key(state: &mut AppState, cache: &RenderCache, key: i32) -> bool {
    let page = (cache.playlist_area.height() - 1).max(1);
    match key {
        KEY_UP => move_cursor(state, -1),
        KEY_DOWN => move_cursor(state, 1),
        KEY_PAGE_UP => move_cursor(state, -page),
        KEY_PAGE_DOWN => move_cursor(state, page),
        KEY_HOME | KEY_END => {
            if let Some(last) = state.playlist.len().checked_sub(1) {
                let first = key == KEY_HOME;
                state.cursor = Some(if first { 0 } else { last });
                state.notice = if first {
                    "Queue: first track"
                } else {
                    "Queue: last track"
                }
                .to_string();
            }
        }
        KEY_ENTER => {
            let index = state.cursor.or(state.track.index);
            request_play(state, index);
        }
        _ => return false,
    }
    true
}

/// Экраны S8, запрос LRC, очистка кэша и фильтр источника. `true` — клавиша разобрана.
fn handle_screen_open_key(state: &mut AppState, key: i32) -> bool {
    let (screen, notice) = if is_key(key, b'a') {
        (Screen::Add, "Add: paste a link or type a query")
    } else if key == i32::from(b'0') {
        (Screen::Sources, "Sources: UP/DOWN, ENTER edits or applies")
    } else if is_key(key, b'f') {
        (Screen::Downloads, "Downloads: ESC closes")
    } else if is_key(key, b'x') {
        (Screen::Services, "Open the track in its service")
    } else {
        if is_key(key, b'y') {
            match state.track.index {
                Some(index) => {
                    state.request(ScreenAction::FetchLyrics(index));
                    state.notice = "Looking for lyrics...".to_string();
                }
                None => state.notice = "No track selected".to_string(),
            }
            return true;
        }
        if is_key(key, b'w') {
            state.request(ScreenAction::ClearCache);
            return true;
        }
        if is_key(key, b's') {
            screens::cycle_source_filter(state);
            return true;
        }
        return false;
    };
    screens::open_screen(state, screen);
    state.notice = notice.to_string();
    true
}

/// Клавиши плеера и оформления. Проверки не взаимоисключающие, как в C++.
fn handle_player_key(player: &mut dyn PlayerControl, state: &mut AppState, key: i32) {
    if is_key(key, b'q') || key == KEY_ESCAPE {
        state.running = false;
    }
    if key == i32::from(b' ') {
        player.toggle_pause();
    }
    if is_key(key, b'r') {
        player.seek(0);
    }
    if key == i32::from(b'+') || key == i32::from(b'=') {
        player.change_volume(VOLUME_STEP);
    }
    if key == i32::from(b'-') {
        player.change_volume(-VOLUME_STEP);
    }
    if is_key(key, b'm') {
        player.toggle_mute();
        state.notice = if player.muted() {
            "Sound muted, press M to restore"
        } else {
            "Sound on"
        }
        .to_string();
    }
    if is_key(key, b'l') {
        player.toggle_loop();
        state.notice = if player.looped() {
            "Repeat: on"
        } else {
            "Repeat: off"
        }
        .to_string();
    }
    // Список треков живёт в `main`: экран поднимает просьбу, сам он файлов не открывает.
    if is_key(key, b'n') {
        state.request(ScreenAction::ChangeTrack(1));
    }
    if is_key(key, b'p') {
        state.request(ScreenAction::ChangeTrack(-1));
    }
    if key == i32::from(b'[') || key == i32::from(b']') {
        let direction = if key == i32::from(b']') { 1 } else { -1 };
        state.seek_step_ms = next_seek_step(state.seek_step_ms, direction);
        state.notice = format!("Seek step: {} s", state.seek_step_ms / 1000);
    }
    // Сдвиг текста: запятая и точка — 100 мс, угловые скобки — 1000 мс.
    if key == i32::from(b',') {
        set_offset(state, -LYRIC_OFFSET_STEP_MS);
    }
    if key == i32::from(b'.') {
        set_offset(state, LYRIC_OFFSET_STEP_MS);
    }
    if key == i32::from(b'<') {
        set_offset(state, -LYRIC_OFFSET_FAST_STEP_MS);
    }
    if key == i32::from(b'>') {
        set_offset(state, LYRIC_OFFSET_FAST_STEP_MS);
    }
    if key == i32::from(b'\\') {
        state.lyrics_offset = 0;
        settings_changed(state, "Lyrics offset reset to the file timings".to_string());
    }
    if is_key(key, b't') {
        state.lyrics_mode = next_lyrics_mode(state.lyrics_mode);
        let notice = format!("Lyrics view: {}", lyrics_mode_label(state.lyrics_mode));
        settings_changed(state, notice);
    }
    // Оформление: всё это поля настроек, поэтому сразу пишется в config.json.
    if is_key(key, b'k') {
        state.theme = next_theme_index(state.theme, 1);
        let notice = format!("Theme: {}", theme_title(state.theme));
        settings_changed(state, notice);
    }
    if is_key(key, b'b') {
        state.bar_style = state.bar_style.next();
        let notice = format!("Bar characters: {}", state.bar_style.title());
        settings_changed(state, notice);
    }
    if is_key(key, b'v') {
        state.layout_mode = state.layout_mode.next();
        let notice = format!("Layout: {}", state.layout_mode.title());
        settings_changed(state, notice);
    }
    if is_key(key, b'c') {
        state.center = !state.center;
        let notice = if state.center {
            "Cover and text are centered"
        } else {
            "Cover and text are left-aligned"
        };
        settings_changed(state, notice.to_string());
    }
    // Z и Shift+Z: X занят открытием трека в сервисе.
    if is_key(key, b'z') {
        let steps = if key == i32::from(b'Z') { 1 } else { -1 };
        state.art_scale = next_art_scale(state.art_scale, steps);
        let notice = format!("Cover scale: {}%", state.art_scale);
        settings_changed(state, notice);
    }
    // Shift+[ и Shift+] — скорость вращения обложки, рядом с шагом перемотки.
    if key == i32::from(b'{') || key == i32::from(b'}') {
        let steps = if key == i32::from(b'}') { 1 } else { -1 };
        state.art_speed = next_art_speed(state.art_speed, steps);
        let notice = format!("Cover speed: {}%", state.art_speed);
        settings_changed(state, notice);
    }
    // Клавиши 1–9: 1 — 10 %, 9 — 90 % длительности. Ноль занят экраном
    // источников, поэтому «в начало» остаётся за Home и R.
    if (i32::from(b'1')..=i32::from(b'9')).contains(&key) {
        let digit = key - i32::from(b'0');
        player.seek(percent_position(player.duration(), digit));
        state.notice = format!("Jump to {}%", digit * 10);
    }
    match key {
        KEY_LEFT => {
            let target = player.position() - state.seek_step_ms;
            player.seek(target);
        }
        KEY_RIGHT => {
            let target = player.position() + state.seek_step_ms;
            player.seek(target);
        }
        KEY_UP => player.change_volume(VOLUME_STEP),
        KEY_DOWN => player.change_volume(-VOLUME_STEP),
        KEY_HOME => player.seek(0),
        KEY_END => {
            let duration = player.duration();
            if duration > 0 {
                player.seek((duration - 1000).max(0));
            }
        }
        // PgUp/PgDn вне очереди меняют число видимых строк текста.
        KEY_PAGE_UP | KEY_PAGE_DOWN => {
            let lines = if key == KEY_PAGE_UP {
                state.visible_lines + 2
            } else {
                state.visible_lines.saturating_sub(2)
            };
            state.visible_lines = clamp_visible_lyric_lines(lines);
            let notice = format!("Lyrics lines: {}", state.visible_lines);
            settings_changed(state, notice);
        }
        _ => {}
    }
}

/// Разбирает все нажатия и клики, накопившиеся с прошлого кадра. Текст
/// передаётся изменяемым: редактор таймкодов правит метки на месте. Клетки
/// последнего кадра нужны, чтобы понять, в какую панель попала мышь.
pub fn handle_input(
    player: &mut dyn PlayerControl,
    state: &mut AppState,
    lyrics: &mut Lyrics,
    cache: &RenderCache,
    input: &InputBatch,
) {
    // Открытый экран S8 забирает клавиатуру целиком: буквы в поле ввода не
    // должны переключать трек, тему или выключать звук. Мышь там не работает.
    if state.screen != Screen::Player {
        screens::handle_screen_keys(state, &input.keys);
        return;
    }

    for click in &input.clicks {
        handle_click(player, state, cache, click);
    }

    for press in &input.keys {
        let key = press.code;
        // Экран мог открыться предыдущей клавишей этого же кадра: тогда остаток
        // нажатий — уже ввод экрана, а не горячие клавиши плеера.
        if state.screen != Screen::Player {
            screens::handle_screen_keys(state, std::slice::from_ref(press));
            continue;
        }
        if state.help_mode {
            if is_key(key, b'q') {
                state.running = false;
            }
            if is_key(key, b'h') || key == i32::from(b'?') || key == KEY_ESCAPE || key == KEY_ENTER
            {
                state.help_mode = false;
            }
            continue;
        }
        if is_key(key, b'h') || key == i32::from(b'?') {
            state.help_mode = true;
            continue;
        }

        if state.edit_mode {
            if handle_editor_key(player, state, lyrics, key) {
                continue;
            }
        } else if is_key(key, b'e') {
            if lyrics.lines.is_empty() {
                state.notice = "No synchronized lines to edit".to_string();
            } else {
                state.edit_mode = true;
                state.edit_index =
                    active_lyric_index(&lyrics.lines, player.position(), state.lyrics_offset)
                        .unwrap_or(0);
                state.notice = "Timing editor: SPACE stamp, S save, ESC close".to_string();
            }
            continue;
        }

        if handle_screen_open_key(state, key) {
            continue;
        }

        if key == KEY_TAB {
            if state.focus == Focus::Player && state.playlist.is_empty() {
                state.notice = "The queue is empty".to_string();
            } else if state.focus == Focus::Player {
                state.focus = Focus::Playlist;
                state.notice = "Focus: queue".to_string();
            } else {
                state.focus = Focus::Player;
                state.notice = "Focus: player".to_string();
            }
            continue;
        }

        // Стрелки, колесо и Enter относятся к панели в фокусе, остальное — плееру.
        if state.focus == Focus::Playlist && handle_queue_key(state, cache, key) {
            continue;
        }

        handle_player_key(player, state, key);
    }
}
