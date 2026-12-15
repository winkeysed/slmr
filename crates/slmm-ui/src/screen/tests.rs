//! Тесты состояния экранов и снимки кадра без консоли и без звука.
//! По одной группе на экран, в порядке плана: плеер → очередь → help →
//! add/search → sources/downloads/services.

use slmm_core::art::AsciiArt;
use slmm_core::keys::{KEY_DOWN, KEY_END, KEY_LEFT, KEY_RIGHT, KEY_UP};
use slmm_core::layout::inside;
use slmm_core::lyrics::{LyricLine, Lyrics, LyricsMode};
use slmm_core::music_source::SourceTrack;
use slmm_core::source_link::SourceKind;

use super::*;
use crate::canvas::Canvas;

// ---------------------------------------------------------------------------
// Обвязка
// ---------------------------------------------------------------------------

/// Плеер без звука: запоминает команды, чтобы тест их проверил.
#[derive(Debug)]
struct FakePlayer {
    position: i64,
    duration: i64,
    volume: i32,
    muted: bool,
    looped: bool,
    paused: bool,
    message: String,
    seeks: Vec<i64>,
}

impl Default for FakePlayer {
    fn default() -> Self {
        Self {
            position: 10_000,
            duration: 100_000,
            volume: 500,
            muted: false,
            looped: false,
            paused: false,
            message: String::new(),
            seeks: Vec::new(),
        }
    }
}

impl PlayerControl for FakePlayer {
    fn position(&mut self) -> i64 {
        self.position
    }
    fn duration(&self) -> i64 {
        self.duration
    }
    fn state(&mut self) -> PlayState {
        if self.paused {
            PlayState::Paused
        } else {
            PlayState::Playing
        }
    }
    fn volume(&self) -> i32 {
        self.volume
    }
    fn effective_volume(&self) -> i32 {
        if self.muted { 0 } else { self.volume }
    }
    fn muted(&self) -> bool {
        self.muted
    }
    fn looped(&self) -> bool {
        self.looped
    }
    fn demo(&self) -> bool {
        false
    }
    fn paused(&self) -> bool {
        self.paused
    }
    fn message(&self) -> String {
        self.message.clone()
    }
    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }
    fn seek(&mut self, milliseconds: i64) {
        let target = milliseconds.clamp(0, self.duration);
        self.seeks.push(target);
        self.position = target;
    }
    fn change_volume(&mut self, delta: i32) {
        self.volume = (self.volume + delta).clamp(0, 1000);
    }
    fn set_volume(&mut self, value: i32) {
        self.volume = value.clamp(0, 1000);
    }
    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }
    fn toggle_loop(&mut self) {
        self.looped = !self.looped;
    }
}

fn ch(c: char) -> KeyPress {
    KeyPress::ascii(c)
}

fn key(code: i32) -> KeyPress {
    KeyPress::key(code)
}

fn enter() -> KeyPress {
    key(13)
}

fn escape() -> KeyPress {
    key(27)
}

fn backspace() -> KeyPress {
    key(8)
}

fn line(time: i64, text: &str) -> LyricLine {
    LyricLine {
        time,
        text: text.to_string(),
    }
}

fn sample_lyrics() -> Lyrics {
    Lyrics {
        lines: vec![
            line(0, "first line"),
            line(5_000, "second line"),
            line(15_000, "third line"),
            line(30_000, "fourth line"),
        ],
        ..Lyrics::default()
    }
}

fn item(title: &str, artist: &str) -> PlaylistItem {
    PlaylistItem {
        title: title.to_string(),
        artist: artist.to_string(),
        badge: "[\u{0444}\u{0430}\u{0439}\u{043b}]".to_string(),
        ..PlaylistItem::default()
    }
}

fn state_with_queue() -> AppState {
    let mut state = AppState::default();
    state.playlist = vec![
        item("Alpha", "Ann"),
        item("Beta", "Bob"),
        item("Gamma", "Gil"),
    ];
    state.track = TrackView {
        title: "Beta".to_string(),
        artist: "Bob".to_string(),
        index: Some(1),
        count: 3,
        ..TrackView::default()
    };
    state
}

/// Нажатия без мыши против пустого кэша.
fn press(player: &mut FakePlayer, state: &mut AppState, keys: &[KeyPress]) {
    let mut lyrics = sample_lyrics();
    press_with(player, state, &mut lyrics, keys);
}

fn press_with(
    player: &mut FakePlayer,
    state: &mut AppState,
    lyrics: &mut Lyrics,
    keys: &[KeyPress],
) {
    let cache = RenderCache::default();
    handle_input(
        player,
        state,
        lyrics,
        &cache,
        &InputBatch::keys(keys.iter().copied()),
    );
}

fn typed(text: &str) -> Vec<KeyPress> {
    text.chars().map(KeyPress::ascii).collect()
}

struct Frame {
    canvas: Canvas,
    cache: RenderCache,
}

impl Frame {
    fn text(&self) -> String {
        self.canvas.snapshot_text()
    }

    fn row(&self, row: i32) -> String {
        self.canvas.row_text(row)
    }
}

fn draw(player: &mut FakePlayer, state: &AppState, width: usize, height: usize) -> Frame {
    let mut canvas = Canvas::new();
    canvas.begin(width, height);
    let mut cache = RenderCache::default();
    let lyrics = sample_lyrics();
    render(
        &mut canvas,
        player,
        &AsciiArt::default(),
        &lyrics.lines,
        true,
        &mut cache,
        state,
        0,
    );
    Frame { canvas, cache }
}

// ---------------------------------------------------------------------------
// Плеер
// ---------------------------------------------------------------------------

#[test]
fn small_window_asks_to_grow() {
    let frame = draw(&mut FakePlayer::default(), &AppState::default(), 60, 20);
    assert_eq!(
        frame.row(2),
        " Increase the terminal window to at least 72x22."
    );
    assert_eq!(frame.row(4), " Q - quit");
    assert!(frame.cache.seek_area.is_empty());
}

#[test]
fn player_frame_shows_title_counter_state_and_clock() {
    let mut player = FakePlayer::default();
    let frame = draw(&mut player, &state_with_queue(), 120, 30);
    let text = frame.text();
    assert!(text.contains(" SLMM "), "{text}");
    assert!(text.contains(" PLAYING "), "{text}");
    // Название капсом, исполнитель как есть, счётчик позиции в очереди.
    assert!(text.contains("BETA"), "{text}");
    assert!(text.contains(" 2/3 "), "{text}");
    assert!(text.contains("0:10 / 1:40"), "{text}");
    assert!(text.contains("-1:30"), "{text}");
    assert!(text.contains("VOL"), "{text}");
    assert!(text.contains("50%"), "{text}");
    assert!(text.contains("STEP 5s"), "{text}");
    assert!(!frame.cache.seek_area.is_empty());
}

#[test]
fn no_track_shows_dots_and_no_counter() {
    let frame = draw(&mut FakePlayer::default(), &AppState::default(), 100, 30);
    let text = frame.text();
    assert!(text.contains(&".".repeat(20)), "{text}");
    assert!(!text.contains(" 0/0 "), "{text}");
}

#[test]
fn player_error_wins_over_notice_in_status_row() {
    let mut player = FakePlayer {
        message: "Cannot open the file".to_string(),
        ..FakePlayer::default()
    };
    let mut state = AppState::default();
    state.notice = "Volume 50%".to_string();
    let frame = draw(&mut player, &state, 100, 30);
    let text = frame.text();
    assert!(text.contains("Cannot open the file"), "{text}");
    assert!(!text.contains("Volume 50%"), "{text}");
}

#[test]
fn space_pauses_and_arrows_seek_by_step() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch(' ')]);
    assert!(player.paused);

    press(&mut player, &mut state, &[key(KEY_RIGHT)]);
    assert_eq!(player.position, 15_000);
    press(&mut player, &mut state, &[ch(']'), key(KEY_LEFT)]);
    assert_eq!(state.seek_step_ms, 10_000);
    assert_eq!(player.position, 5_000);
}

#[test]
fn digits_jump_by_tenths_and_end_stops_a_second_before() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('3')]);
    assert_eq!(player.position, 30_000);
    assert_eq!(state.notice, "Jump to 30%");
    press(&mut player, &mut state, &[key(KEY_END)]);
    assert_eq!(player.position, 99_000);
}

#[test]
fn volume_mute_and_repeat_keys() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('+'), key(KEY_UP), ch('-')]);
    assert_eq!(player.volume, 550);
    press(&mut player, &mut state, &[ch('m')]);
    assert!(player.muted);
    assert_eq!(state.notice, "Sound muted, press M to restore");
    press(&mut player, &mut state, &[ch('L')]);
    assert!(player.looped);
    assert_eq!(state.notice, "Repeat: on");
}

#[test]
fn track_change_is_a_request_not_an_action() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('n'), ch('n'), ch('P')]);
    assert_eq!(
        state.take_actions(),
        vec![ScreenAction::ChangeTrack(1), ScreenAction::ChangeTrack(-1)]
    );
    assert!(state.take_actions().is_empty());
}

#[test]
fn appearance_keys_change_state_and_ask_to_save_once() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(
        &mut player,
        &mut state,
        &[
            ch('k'),
            ch('b'),
            ch('v'),
            ch('c'),
            ch('Z'),
            ch('}'),
            ch('.'),
        ],
    );
    assert_eq!(state.theme, 1);
    assert_ne!(state.bar_style, AppState::default().bar_style);
    assert_ne!(state.layout_mode, AppState::default().layout_mode);
    assert!(state.center);
    assert!(state.art_scale > 100);
    assert!(state.art_speed > 100);
    assert_eq!(state.lyrics_offset, 100);
    assert_eq!(state.take_actions(), vec![ScreenAction::SaveSettings]);
}

#[test]
fn page_keys_change_visible_lyric_lines() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(
        &mut player,
        &mut state,
        &[key(slmm_core::keys::KEY_PAGE_UP)],
    );
    assert_eq!(state.visible_lines, 11);
    press(
        &mut player,
        &mut state,
        &[key(slmm_core::keys::KEY_PAGE_DOWN)],
    );
    assert_eq!(state.visible_lines, 9);
}

#[test]
fn quit_by_q_and_escape() {
    for quit in [ch('q'), ch('Q'), escape()] {
        let mut state = AppState::default();
        press(&mut FakePlayer::default(), &mut state, &[quit]);
        assert!(!state.running);
    }
}

#[test]
fn russian_layout_does_not_break_hot_keys() {
    // Русская раскладка: клавиша M даёт «ь», но код — по физической клавише.
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(
        &mut player,
        &mut state,
        &[KeyPress::typed(i32::from(b'm'), '\u{044c}')],
    );
    assert!(player.muted);
}

// ---------------------------------------------------------------------------
// Редактор таймкодов и текст
// ---------------------------------------------------------------------------

#[test]
fn editor_stamps_monotonic_times_and_asks_to_save() {
    let mut player = FakePlayer {
        position: 6_000,
        ..FakePlayer::default()
    };
    let mut state = AppState::default();
    let mut lyrics = sample_lyrics();
    press_with(&mut player, &mut state, &mut lyrics, &[ch('e')]);
    assert!(state.edit_mode);
    assert_eq!(state.edit_index, 1, "редактор начинает с активной строки");

    press_with(&mut player, &mut state, &mut lyrics, &[ch(' ')]);
    assert_eq!(lyrics.lines[1].time, 6_000);
    assert_eq!(state.edit_index, 2);

    // Время раньше предыдущей метки поднимается до неё + 1 мс.
    player.position = 1_000;
    press_with(&mut player, &mut state, &mut lyrics, &[ch(' ')]);
    assert_eq!(lyrics.lines[2].time, 6_001);

    // В редакторе пробел не ставит паузу, а S не меняет фильтр источника.
    assert!(!player.paused);
    press_with(&mut player, &mut state, &mut lyrics, &[ch('s')]);
    assert_eq!(state.take_actions(), vec![ScreenAction::SaveLyrics]);
    assert_eq!(state.source_filter, SourceKind::Unknown);

    press_with(
        &mut player,
        &mut state,
        &mut lyrics,
        &[backspace(), escape()],
    );
    assert_eq!(state.edit_index, 2);
    assert!(!state.edit_mode);
    assert!(state.running, "Esc закрывает редактор, а не программу");
}

#[test]
fn editor_without_changes_does_not_save() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('e'), ch('s')]);
    assert_eq!(state.notice, "No timing changes to save");
    assert!(state.take_actions().is_empty());
}

#[test]
fn editor_needs_lyrics() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    let mut lyrics = Lyrics::default();
    press_with(&mut player, &mut state, &mut lyrics, &[ch('e')]);
    assert!(!state.edit_mode);
    assert_eq!(state.notice, "No synchronized lines to edit");
}

#[test]
fn lyrics_panel_marks_the_active_line_with_time() {
    let mut player = FakePlayer {
        position: 6_000,
        ..FakePlayer::default()
    };
    let frame = draw(&mut player, &AppState::default(), 120, 30);
    let text = frame.text();
    let active = text
        .lines()
        .find(|row| row.contains("second line"))
        .expect("активная строка на экране");
    assert!(active.contains("\u{25B8}"), "{active}");
    assert!(active.contains("[0:05]"), "{active}");
    assert!(text.contains(" TEXT "), "{text}");
}

#[test]
fn lyrics_offset_and_mode_show_in_the_frame() {
    let mut state = AppState::default();
    state.lyrics_offset = 1_500;
    let text = draw(&mut FakePlayer::default(), &state, 120, 30).text();
    assert!(text.contains("OFFSET"), "{text}");

    state.lyrics_offset = 0;
    state.lyrics_mode = LyricsMode::OnlyLyrics;
    let text = draw(&mut FakePlayer::default(), &state, 120, 30).text();
    assert!(
        text.contains(slmm_core::lyrics::lyrics_mode_label(LyricsMode::OnlyLyrics)),
        "{text}"
    );
}

#[test]
fn lyric_shift_only_for_the_neighbouring_line() {
    let mut player = FakePlayer {
        position: 0,
        ..FakePlayer::default()
    };
    let state = AppState::default();
    let lyrics = sample_lyrics();
    let mut canvas = Canvas::new();
    let mut cache = RenderCache::default();
    let mut frame_at = |player: &mut FakePlayer, cache: &mut RenderCache, now: i64| {
        canvas.begin(120, 30);
        render(
            &mut canvas,
            player,
            &AsciiArt::default(),
            &lyrics.lines,
            true,
            cache,
            &state,
            now,
        );
    };
    frame_at(&mut player, &mut cache, 0);
    assert_eq!(cache.lyric_shift, 0, "первый кадр без анимации");

    player.position = 5_000;
    frame_at(&mut player, &mut cache, 1_000);
    assert_ne!(cache.lyric_shift, 0, "соседняя строка даёт сдвиг");
    frame_at(&mut player, &mut cache, 1_000 + lyrics::LYRIC_SHIFT_MS);
    assert_eq!(cache.lyric_shift, 0, "сдвиг догорает по часам");

    // Перемотка через строку: текст встаёт на место сразу.
    player.position = 31_000;
    frame_at(&mut player, &mut cache, 2_000);
    assert_eq!(cache.lyric_shift, 0);
}

use render::lyrics;

// ---------------------------------------------------------------------------
// Очередь
// ---------------------------------------------------------------------------

#[test]
fn tab_on_empty_queue_keeps_player_focus() {
    let mut state = AppState::default();
    press(&mut FakePlayer::default(), &mut state, &[key(9)]);
    assert_eq!(state.focus, Focus::Player);
    assert_eq!(state.notice, "The queue is empty");
}

#[test]
fn queue_cursor_moves_in_a_circle_and_enter_requests_play() {
    let mut player = FakePlayer::default();
    let mut state = state_with_queue();
    press(&mut player, &mut state, &[key(9)]);
    assert_eq!(state.focus, Focus::Playlist);

    // Курсор начинает с играющего трека и идёт по кругу.
    press(&mut player, &mut state, &[key(KEY_DOWN), key(KEY_DOWN)]);
    assert_eq!(state.cursor, Some(0));
    assert_eq!(state.notice, "Queue: Alpha");
    press(&mut player, &mut state, &[key(KEY_UP)]);
    assert_eq!(state.cursor, Some(2));

    // Стрелки в фокусе очереди не меняют громкость.
    assert_eq!(player.volume, 500);

    press(&mut player, &mut state, &[enter()]);
    assert_eq!(state.take_actions(), vec![ScreenAction::Play(2)]);
}

#[test]
fn queue_panel_lists_tracks_with_badges_and_marks() {
    let mut state = state_with_queue();
    state.playlist[2].status = "error 404".to_string();
    state.playlist[0].lrc = true;
    let frame = draw(&mut FakePlayer::default(), &state, 120, 30);
    let text = frame.text();
    assert!(text.contains(" QUEUE 2/3 "), "{text}");
    assert!(text.contains("Alpha"), "{text}");
    assert!(text.contains("[LRC]"), "{text}");
    assert!(text.contains("error 404"), "{text}");
    let playing = text
        .lines()
        .find(|row| row.contains("Beta  Bob"))
        .expect("играющий трек в списке");
    assert!(
        playing.contains("\u{25B8}"),
        "курсор на играющем: {playing}"
    );
}

#[test]
fn click_in_queue_plays_the_row_under_the_mouse() {
    let mut player = FakePlayer::default();
    let mut state = state_with_queue();
    // Без обложки очередь занимает всю левую колонку.
    state.lyrics_mode = LyricsMode::OnlyLyrics;
    let frame = draw(&mut player, &state, 100, 30);
    let area = frame.cache.playlist_area;
    assert!(!area.is_empty(), "очередь должна быть на экране");

    let click = MouseClick {
        row: area.top + 2,
        column: area.left + 3,
        wheel: 0,
    };
    handle_input(
        &mut player,
        &mut state,
        &mut sample_lyrics(),
        &frame.cache,
        &InputBatch::clicks([click]),
    );
    assert_eq!(state.focus, Focus::Playlist);
    assert_eq!(state.take_actions(), vec![ScreenAction::Play(2)]);
}

#[test]
fn click_on_seek_bar_jumps_and_wheel_changes_volume() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    let frame = draw(&mut player, &state, 120, 30);
    let seek = frame.cache.seek_area;
    assert!(!seek.is_empty());

    let middle = MouseClick {
        row: seek.top,
        // Середина полосы даёт ровно 5 десятых при любой чётности ширины.
        column: seek.left + (seek.width() + 1) / 2 - 1,
        wheel: 0,
    };
    let wheel_up = MouseClick {
        row: 1,
        column: 1,
        wheel: 1,
    };
    assert!(!inside(&frame.cache.playlist_area, 1, 1));
    handle_input(
        &mut player,
        &mut state,
        &mut sample_lyrics(),
        &frame.cache,
        &InputBatch::clicks([middle, wheel_up]),
    );
    assert_eq!(player.seeks, vec![50_000]);
    assert_eq!(player.volume, 550);
    assert_eq!(state.notice, "Volume 55%");
}

// ---------------------------------------------------------------------------
// Справка
// ---------------------------------------------------------------------------

#[test]
fn help_opens_closes_and_swallows_player_keys() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('h'), ch(' '), ch('m')]);
    assert!(state.help_mode);
    assert!(
        !player.paused && !player.muted,
        "в справке клавиши плеера не работают"
    );
    press(&mut player, &mut state, &[ch('?')]);
    assert!(!state.help_mode);

    // Любой клик закрывает справку.
    state.help_mode = true;
    handle_input(
        &mut player,
        &mut state,
        &mut sample_lyrics(),
        &RenderCache::default(),
        &InputBatch::clicks([MouseClick {
            row: 5,
            column: 5,
            wheel: 0,
        }]),
    );
    assert!(!state.help_mode);
}

#[test]
fn help_frame_lists_keys_and_appearance() {
    let mut state = AppState::default();
    state.help_mode = true;
    let text = draw(&mut FakePlayer::default(), &state, 120, 30).text();
    assert!(text.contains("Keyboard and mouse"), "{text}");
    assert!(text.contains("Pause / resume"), "{text}");
    assert!(text.contains("Theme "), "{text}");
    assert!(text.contains("close help"), "{text}");
}

#[test]
fn help_on_a_low_window_keeps_every_column() {
    // В C++ первая колонка упиралась в низ и обрывала остальные.
    let mut state = AppState::default();
    state.help_mode = true;
    let text = draw(&mut FakePlayer::default(), &state, 100, 22).text();
    assert!(text.contains("Pause / resume"), "{text}");
    let second_column = render::help::HELP_KEYS.len().div_ceil(2);
    let (_, action) = render::help::HELP_KEYS[second_column];
    assert!(text.contains(action), "нет второй колонки: {text}");
}

// ---------------------------------------------------------------------------
// Add и Search
// ---------------------------------------------------------------------------

#[test]
fn add_screen_takes_all_keys_and_resolves_then_confirms() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    let mut keys = vec![ch('a')];
    keys.extend(typed("sc/mq"));
    press(&mut player, &mut state, &keys);
    assert_eq!(state.screen, Screen::Add);
    assert_eq!(
        state.input, "sc/mq",
        "буквы идут в поле, а не в горячие клавиши"
    );
    assert!(!player.muted);
    assert!(state.running);

    press(&mut player, &mut state, &[enter()]);
    assert_eq!(state.take_actions(), vec![ScreenAction::AddSubmit]);

    // main ответил предпросмотром: второй Enter добавляет.
    state.add_preview_ready = true;
    state.add_preview_query = state.input.clone();
    state.add_preview = vec![SourceTrack {
        kind: SourceKind::Deezer,
        title: "Song".to_string(),
        ..SourceTrack::default()
    }];
    press(&mut player, &mut state, &[enter()]);
    assert_eq!(state.take_actions(), vec![ScreenAction::AddConfirm]);

    // Правка строки сбрасывает устаревший предпросмотр.
    press(&mut player, &mut state, &[backspace()]);
    assert_eq!(state.input, "sc/m");
    assert!(!state.add_preview_ready);
    assert!(state.add_preview.is_empty());

    press(&mut player, &mut state, &[escape()]);
    assert_eq!(state.screen, Screen::Player);
    assert!(state.input.is_empty());
    assert!(state.running, "Esc закрывает экран, а не программу");
}

#[test]
fn add_takes_key_position_and_search_takes_layout_character() {
    // Русская раскладка, клавиша N: ссылка получает «n», поиск — «т».
    let n_on_russian = KeyPress::typed(i32::from(b'n'), '\u{0442}');
    let mut player = FakePlayer::default();

    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('a'), n_on_russian]);
    assert_eq!(state.input, "n");
}

#[test]
fn sources_screen_asks_to_fill_and_edits_ascii_fields() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('0')]);
    assert_eq!(state.screen, Screen::Sources);
    assert_eq!(state.take_actions(), vec![ScreenAction::FillSources]);

    // Строка client id: Enter открывает редактор, буквы — по позиции клавиши.
    press(&mut player, &mut state, &[key(KEY_DOWN), enter()]);
    assert!(state.sources.editing);
    press(
        &mut player,
        &mut state,
        &[
            ch('a'),
            KeyPress::typed(i32::from(b'b'), '\u{0438}'),
            ch('S'),
            backspace(),
            ch('1'),
            enter(),
        ],
    );
    assert!(!state.sources.editing);
    assert_eq!(state.sources.proxy, "ab1");
    assert_eq!(state.take_actions(), vec![ScreenAction::ApplySources]);
    assert_eq!(
        state.source_filter,
        SourceKind::Unknown,
        "в редакторе S — это буква"
    );

    // Esc в редакторе отменяет правку и не закрывает экран.
    press(&mut player, &mut state, &[enter(), ch('z'), escape()]);
    assert_eq!(state.sources.proxy, "ab1");
    assert_eq!(state.screen, Screen::Sources);
    assert!(state.take_actions().is_empty());
}

#[test]
fn sources_rows_toggle_step_and_request_actions() {
    let mut player = FakePlayer::default();
    let mut state = AppState::default();
    state.screen = Screen::Sources;
    press(&mut player, &mut state, &[ch(' ')]);
    assert!(!state.sources.lrclib_enabled);

    // Предел кэша: вправо и влево без перехода по кругу.
    let to_limit = vec![key(KEY_DOWN); 3];
    press(&mut player, &mut state, &to_limit);
    assert_eq!(state.sources.row, 3);
    press(&mut player, &mut state, &[key(KEY_RIGHT), key(KEY_RIGHT)]);
    assert_eq!(state.sources.cache_limit_mb, 500);
    press(
        &mut player,
        &mut state,
        &[key(KEY_LEFT), key(KEY_LEFT), key(KEY_LEFT)],
    );
    assert_eq!(state.sources.cache_limit_mb, 0);

    press(
        &mut player,
        &mut state,
        &[key(KEY_DOWN), key(KEY_DOWN), enter()],
    );
    assert_eq!(state.sources.row, 5);
    let actions = state.take_actions();
    assert!(actions.contains(&ScreenAction::ApplySources));
    assert_eq!(
        actions.last(),
        Some(&ScreenAction::Sources(SourcesAction::NetCheck))
    );

    // Ниже последней строки курсор не уходит.
    press(&mut player, &mut state, &[key(KEY_DOWN)]);
    assert_eq!(state.sources.row, SOURCES_ROW_COUNT - 1);
}

#[test]
fn sources_frame_shows_values_and_report() {
    let mut state = AppState::default();
    state.screen = Screen::Sources;
    state.sources.proxy = "socks5://127.0.0.1:40000".to_string();
    state.sources.cache_limit_mb = 1000;
    state.sources_report = "Direct: ok\nProxy: ok\n".to_string();
    let text = draw(&mut FakePlayer::default(), &state, 100, 30).text();
    assert!(text.contains("SOURCES"), "{text}");
    assert!(text.contains("socks5://127.0.0.1:40000"), "{text}");
    assert!(text.contains("1000 MB"), "{text}");
    assert!(text.contains("Direct: ok"), "{text}");
    assert!(text.contains("Proxy: ok"), "{text}");
}

#[test]
fn downloads_lists_external_tracks_and_closes_by_f() {
    let mut state = state_with_queue();
    state.playlist[1].external = true;
    state.playlist[1].badge = "[DZ]".to_string();
    state.playlist[1].status = "downloading 43%".to_string();
    state.screen = Screen::Downloads;
    let text = draw(&mut FakePlayer::default(), &state, 100, 30).text();
    assert!(text.contains("DOWNLOADS"), "{text}");
    assert!(text.contains("[DZ] Beta"), "{text}");
    assert!(text.contains("downloading 43%"), "{text}");
    assert!(
        !text.contains("Alpha"),
        "локальные файлы не показываются: {text}"
    );

    // Enter и буквы больше не запускают поиск пустой строки.
    let mut player = FakePlayer::default();
    press(&mut player, &mut state, &[ch('x'), enter()]);
    assert!(state.take_actions().is_empty());
    assert!(state.input.is_empty());
    press(&mut player, &mut state, &[ch('F')]);
    assert_eq!(state.screen, Screen::Player);
}

#[test]
fn services_open_the_track_in_its_service() {
    let mut player = FakePlayer::default();
    let mut state = state_with_queue();
    state.track.source = SourceKind::Spotify;
    press(&mut player, &mut state, &[ch('x')]);
    assert_eq!(state.screen, Screen::Services);
    let text = draw(&mut player, &state, 100, 30).text();
    assert!(text.contains("OPEN IN"), "{text}");
    assert!(text.contains("current source"), "{text}");

    press(&mut player, &mut state, &[key(KEY_DOWN), enter()]);
    assert_eq!(state.screen, Screen::Player);
    assert_eq!(
        state.take_actions(),
        vec![ScreenAction::OpenService(SourceKind::Spotify)]
    );
}

#[test]
fn services_explain_local_files() {
    let mut state = state_with_queue();
    state.screen = Screen::Services;
    state.track.source = SourceKind::Local;
    let text = draw(&mut FakePlayer::default(), &state, 100, 30).text();
    assert!(text.contains("local file"), "{text}");
}

#[test]
fn fetch_lyrics_and_clear_cache_are_requests() {
    let mut player = FakePlayer::default();
    let mut state = state_with_queue();
    press(&mut player, &mut state, &[ch('y'), ch('W')]);
    assert_eq!(
        state.take_actions(),
        vec![ScreenAction::FetchLyrics(1), ScreenAction::ClearCache]
    );

    let mut state = AppState::default();
    press(&mut player, &mut state, &[ch('Y')]);
    assert_eq!(state.notice, "No track selected");
    assert!(state.take_actions().is_empty());
}
