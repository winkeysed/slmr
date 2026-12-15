//! Плеер: один трек за раз, плавная громкость, отложенная пауза, затухание
//! перед концом и повтор. Порт `AudioPlayer` из `mci_player.cpp`: числа и порядок
//! действий в `tick()` те же. Про интерфейс не знает: наружу идут состояние и
//! сообщение для строки статуса.

use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use slmm_core::{DemoTimer, Fader};

use crate::{AudioError, Backend, RodioBackend};

/// Общие часы фейдера и демо-таймера. В C++ `startDemo` терял подставные часы.
pub type Clock = Rc<dyn Fn() -> Instant>;

/// До конца трека меньше этого — трек доиграл.
const END_MARGIN_MS: i64 = 30;
const DEFAULT_VOLUME: i32 = 650;
/// Громкость и выключение звука — короткий переход без щелчка.
const VOLUME_RAMP_MS: i64 = 120;
const SEEK_RAMP_MS: i64 = 150;
/// После стольких сбоев подряд проблема показывается пользователю.
const POSITION_FAILURES_SHOWN: u32 = 5;

/// Длительности переходов громкости, мс. Ноль отключает фейд.
#[derive(Clone, Copy, Debug)]
pub struct FadeOptions {
    /// Нарастание при открытии и продолжении.
    pub in_ms: i64,
    /// Затухание перед паузой.
    pub out_ms: i64,
    /// Затухание в конце трека.
    pub end_ms: i64,
}

impl Default for FadeOptions {
    fn default() -> Self {
        Self {
            in_ms: 700,
            out_ms: 500,
            end_ms: 2_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackMode {
    Idle,
    Playing,
    Paused,
    Finished,
    Failed,
}

pub struct Player {
    backend: Box<dyn Backend>,
    clock: Clock,
    fade: FadeOptions,
    fader: Fader,
    timer: DemoTimer,
    demo: bool,
    opened: bool,
    paused: bool,
    /// Звук выключен кнопкой M, `user_volume` запомнен.
    muted: bool,
    looped: bool,
    user_volume: i32,
    applied_volume: i32,
    duration: i64,
    last_position: i64,
    failures: u32,
    /// Затухание идёт, пауза ставится в `tick()` по его концу.
    pause_pending: bool,
    /// Затухание из-за конца трека уже запущено.
    end_fading: bool,
    /// Перезапуск уже отправлен, ждём позицию у начала.
    loop_restart_pending: bool,
    message: String,
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

impl Player {
    pub fn new() -> Self {
        Self::with_backend(
            Box::new(RodioBackend::default()),
            FadeOptions::default(),
            Rc::new(Instant::now),
        )
    }

    /// Бэкенд и часы задаются снаружи: так тесты идут без звука и без ожидания.
    pub fn with_backend(backend: Box<dyn Backend>, fade: FadeOptions, clock: Clock) -> Self {
        Self {
            backend,
            fader: Fader::with_clock(DEFAULT_VOLUME, shared(&clock)),
            timer: DemoTimer::with_clock(DemoTimer::DEFAULT_DURATION_MS, shared(&clock)),
            clock,
            fade,
            demo: false,
            opened: false,
            paused: false,
            muted: false,
            looped: false,
            user_volume: DEFAULT_VOLUME,
            applied_volume: -1,
            duration: 0,
            last_position: 0,
            failures: 0,
            pause_pending: false,
            end_fading: false,
            loop_restart_pending: false,
            message: String::new(),
        }
    }

    /// Повторное открытие без `close()` запрещено. Текст ошибки также попадает в
    /// `message()`.
    pub fn open(&mut self, path: &Path) -> Result<(), AudioError> {
        if self.opened || self.demo {
            return self.fail(AudioError::Busy);
        }
        let display = std::path::absolute(path)
            .unwrap_or_else(|_| path.to_owned())
            .display()
            .to_string();
        if !path.is_file() {
            return self.fail(AudioError::MissingFile(display));
        }
        let duration = match self.backend.load(path) {
            Ok(duration) => duration,
            Err(error) => return self.fail(error),
        };

        self.opened = true;
        self.paused = false;
        self.pause_pending = false;
        self.end_fading = false;
        self.loop_restart_pending = false;
        self.duration = duration.unwrap_or(0).max(0);
        self.last_position = 0;
        self.failures = 0;
        self.message.clear();

        // Старт с нуля: громкость поднимается плавно, а не прыгает.
        self.applied_volume = -1;
        self.apply_volume(0);
        self.backend.play();
        self.begin_fade_in();
        Ok(())
    }

    pub fn close(&mut self) {
        if !self.opened {
            return;
        }
        self.backend.stop();
        self.opened = false;
        self.paused = false;
        self.pause_pending = false;
        self.end_fading = false;
        self.loop_restart_pending = false;
        self.applied_volume = -1;
        self.last_position = 0;
        self.failures = 0;
        self.fader.jump(0);
    }

    pub fn start_demo(&mut self, duration_ms: i64) {
        self.close();
        self.demo = true;
        self.paused = false;
        self.pause_pending = false;
        self.end_fading = false;
        self.loop_restart_pending = false;
        self.duration = duration_ms.max(1);
        self.last_position = 0;
        self.fader.jump(self.fade_target());
        self.timer = DemoTimer::with_clock(self.duration, shared(&self.clock));
        self.timer.start();
    }

    /// После сна или приостановки ОС: позиция не прыгает вперёд.
    pub fn on_resume(&mut self) {
        if self.demo {
            self.timer.rebase();
        } else if self.opened {
            self.position();
        }
    }

    pub fn demo(&self) -> bool {
        self.demo
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    /// 0 — длительность неизвестна.
    pub fn duration(&self) -> i64 {
        self.duration
    }

    /// Цель, выбранная пользователем: она возвращается после паузы и сохраняется
    /// в настройках, даже когда звук выключен.
    pub fn volume(&self) -> i32 {
        self.user_volume
    }

    /// Уровень прямо сейчас: во время фейда отличается от `volume()`.
    pub fn effective_volume(&self) -> i32 {
        if self.demo {
            return if self.muted { 0 } else { self.user_volume };
        }
        self.fader.value()
    }

    pub fn paused(&self) -> bool {
        if self.demo {
            self.timer.paused()
        } else {
            self.paused
        }
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Повтор одного трека. В C++ — `loop()`, но в Rust это ключевое слово.
    pub fn looped(&self) -> bool {
        self.looped
    }

    pub fn set_loop(&mut self, on: bool) {
        if self.looped != on {
            self.looped = on;
            self.loop_restart_pending = false;
        }
    }

    pub fn toggle_loop(&mut self) {
        self.set_loop(!self.looped);
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn clear_message(&mut self) {
        self.message.clear();
    }

    /// Ошибка позиции не роняет интерфейс: возвращается последнее известное
    /// значение.
    pub fn position(&mut self) -> i64 {
        if self.demo {
            return self.timer.position();
        }
        if !self.opened {
            return self.last_position;
        }
        // Доигравший декодер сбрасывает позицию в ноль: держим конец трека.
        if self.backend.finished() {
            if self.duration > 0 {
                self.last_position = self.duration;
            }
            return self.last_position;
        }
        let Some(value) = self.backend.position() else {
            self.failures += 1;
            if self.failures >= POSITION_FAILURES_SHOWN {
                self.message = "Позиция аудио недоступна, плеер продолжает работу".into();
            }
            return self.last_position;
        };
        self.failures = 0;
        let mut value = value.max(0);
        if self.duration > 0 {
            value = value.min(self.duration);
        }
        self.last_position = value;
        value
    }

    pub fn mode(&mut self) -> PlaybackMode {
        if self.demo {
            return if self.timer.finished() {
                PlaybackMode::Finished
            } else if self.timer.paused() {
                PlaybackMode::Paused
            } else {
                PlaybackMode::Playing
            };
        }
        if !self.opened {
            return PlaybackMode::Idle;
        }
        let position = self.position();
        if self.ended(position) {
            PlaybackMode::Finished
        } else if self.paused {
            PlaybackMode::Paused
        } else {
            PlaybackMode::Playing
        }
    }

    /// Каждый кадр: позиция один раз, затухание конца, громкость, отложенная
    /// пауза, повтор — в этом порядке.
    pub fn tick(&mut self) {
        if self.demo {
            if self.looped && self.timer.finished() {
                self.timer.seek(0);
            }
            return;
        }
        if !self.opened {
            return;
        }

        let current = self.position();

        // Затухание в конце: стартует один раз, когда до конца остаётся `end_ms`.
        if !self.paused && !self.pause_pending && !self.end_fading && self.duration > 0 {
            let remaining = self.duration - current;
            if remaining > 0 && remaining <= self.fade.end_ms {
                self.end_fading = true;
                self.fader.ramp_to(0, remaining);
            }
        }

        let desired = self.fader.value();
        if desired != self.applied_volume {
            self.apply_volume(desired);
        }

        if self.pause_pending && self.fader.finished() {
            self.pause_now();
        }

        // Перезапуск отправляется один раз, дальше ждём позицию у начала: иначе
        // неудачная перемотка повторялась бы каждый кадр.
        if self.looped {
            let finished = self.ended(current);
            if finished && !self.pause_pending && !self.loop_restart_pending {
                self.loop_restart_pending = true;
                self.seek(0);
            } else if !finished {
                self.loop_restart_pending = false;
            }
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.mode() == PlaybackMode::Finished {
            self.seek(0);
            // Пауза, поставленная у самого конца, не требует второго нажатия.
            if !self.demo && self.opened && self.paused {
                self.backend.play();
                self.paused = false;
                self.end_fading = false;
                self.begin_fade_in();
            }
            return;
        }
        if self.demo {
            self.timer.toggle_pause();
            return;
        }
        if !self.opened {
            return;
        }
        // Повторное нажатие во время затухания отменяет паузу.
        if self.pause_pending {
            self.pause_pending = false;
            self.fader
                .ramp_to(self.fade_target(), (self.fade.in_ms / 2).max(1));
            return;
        }
        if self.paused {
            self.backend.play();
            self.paused = false;
            self.end_fading = false;
            self.begin_fade_in();
            return;
        }
        if self.fade.out_ms <= 0 {
            self.fader.jump(0);
            self.apply_volume(0);
            self.pause_now();
            return;
        }
        // Затухание перед паузой; сама пауза — из `tick()`.
        self.pause_pending = true;
        self.fader.ramp_to(0, self.fade.out_ms);
    }

    pub fn seek(&mut self, milliseconds: i64) {
        if self.demo {
            self.timer.seek(milliseconds.clamp(0, self.duration));
            return;
        }
        if !self.opened {
            return;
        }
        let mut target = milliseconds.max(0);
        if self.duration > 0 {
            target = target.min(self.duration - 1);
        }
        // Пауза бэкенда перемоткой не снимается, в отличие от MCI `play from`.
        if let Err(reason) = self.backend.seek(target) {
            self.message = format!("Перемотка не удалась: {reason}");
            return;
        }
        self.last_position = target;
        // Перемотка отменяет отложенную паузу и затухание конца.
        self.pause_pending = false;
        self.end_fading = false;
        if !self.paused {
            self.fader.ramp_to(self.fade_target(), SEEK_RAMP_MS);
        }
    }

    pub fn change_volume(&mut self, delta: i32) {
        self.user_volume = Fader::clamp_value(self.user_volume.saturating_add(delta));
        if self.opened && !self.demo {
            self.ramp_to_target();
        }
    }

    /// Стартовая громкость из настроек: до открытия — без фейда, во время
    /// воспроизведения — коротким переходом.
    pub fn set_volume(&mut self, value: i32) {
        self.user_volume = Fader::clamp_value(value);
        if self.opened {
            self.ramp_to_target();
        } else {
            self.fader.jump(self.fade_target());
        }
    }

    /// Выключение звука с запоминанием: `volume()` не меняется.
    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if self.opened {
            self.ramp_to_target();
        } else {
            self.fader.jump(self.fade_target());
        }
    }

    /// Во время затухания цель не трогаем: трек всё равно уходит в паузу или кончается.
    fn ramp_to_target(&mut self) {
        if !self.paused && !self.pause_pending && !self.end_fading {
            self.fader.ramp_to(self.fade_target(), VOLUME_RAMP_MS);
        }
    }

    /// Неизвестная длительность не мешает: конец виден по пустому декодеру.
    fn ended(&self, position: i64) -> bool {
        self.backend.finished() || (self.duration > 0 && position >= self.duration - END_MARGIN_MS)
    }

    fn pause_now(&mut self) {
        self.backend.pause();
        self.paused = true;
        self.pause_pending = false;
    }

    fn begin_fade_in(&mut self) {
        self.apply_volume(0);
        self.fader.jump(0);
        self.fader.ramp_to(self.fade_target(), self.fade.in_ms);
    }

    fn apply_volume(&mut self, value: i32) {
        let value = Fader::clamp_value(value);
        self.backend.set_volume(value);
        self.applied_volume = value;
    }

    /// Куда должна прийти громкость: ноль при выключенном звуке.
    fn fade_target(&self) -> i32 {
        if self.muted { 0 } else { self.user_volume }
    }

    fn fail(&mut self, error: AudioError) -> Result<(), AudioError> {
        self.message = error.to_string();
        Err(error)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}

fn shared(clock: &Clock) -> impl Fn() -> Instant + 'static {
    let clock = Rc::clone(clock);
    move || (*clock)()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::time::Duration;

    /// Что видит подставной бэкенд. Тест держит вторую ссылку и двигает позицию.
    #[derive(Default)]
    struct State {
        duration: Option<i64>,
        position: Option<i64>,
        finished: bool,
        playing: bool,
        volume: i32,
        seeks: Vec<i64>,
        loads: u32,
    }

    struct Fake(Rc<RefCell<State>>);

    impl Backend for Fake {
        fn load(&mut self, _: &Path) -> Result<Option<i64>, AudioError> {
            let mut state = self.0.borrow_mut();
            state.loads += 1;
            state.position = Some(0);
            state.finished = false;
            Ok(state.duration)
        }
        fn play(&mut self) {
            self.0.borrow_mut().playing = true;
        }
        fn pause(&mut self) {
            self.0.borrow_mut().playing = false;
        }
        fn seek(&mut self, ms: i64) -> Result<(), String> {
            let mut state = self.0.borrow_mut();
            state.seeks.push(ms);
            state.position = Some(ms);
            state.finished = false;
            Ok(())
        }
        fn set_volume(&mut self, volume: i32) {
            self.0.borrow_mut().volume = volume;
        }
        fn position(&self) -> Option<i64> {
            self.0.borrow().position
        }
        fn finished(&self) -> bool {
            self.0.borrow().finished
        }
        fn stop(&mut self) {
            self.0.borrow_mut().playing = false;
        }
    }

    struct Rig {
        player: Player,
        state: Rc<RefCell<State>>,
        now: Rc<Cell<Instant>>,
        start: Instant,
        file: PathBuf,
    }

    impl Rig {
        fn new(name: &str, duration: Option<i64>) -> Self {
            let state = Rc::new(RefCell::new(State {
                duration,
                ..State::default()
            }));
            let start = Instant::now();
            let now = Rc::new(Cell::new(start));
            let clock: Clock = {
                let now = Rc::clone(&now);
                Rc::new(move || now.get())
            };
            let player = Player::with_backend(
                Box::new(Fake(Rc::clone(&state))),
                FadeOptions::default(),
                clock,
            );
            let file =
                std::env::temp_dir().join(format!("slmm-player-{}-{name}.mp3", std::process::id()));
            std::fs::write(&file, b"fake").expect("файл записан");
            Self {
                player,
                state,
                now,
                start,
                file,
            }
        }

        fn open(&mut self) {
            self.player.open(&self.file).expect("трек открылся");
        }

        /// Время от начала теста и позиция декодера, затем один кадр.
        fn at(&mut self, ms: u64, position: i64) {
            self.now.set(self.start + Duration::from_millis(ms));
            self.state.borrow_mut().position = Some(position);
            self.player.tick();
        }

        fn volume(&self) -> i32 {
            self.state.borrow().volume
        }

        fn playing(&self) -> bool {
            self.state.borrow().playing
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    #[test]
    fn open_fades_in_from_silence() {
        let mut rig = Rig::new("fade-in", Some(200_000));
        rig.open();
        assert!(rig.playing());
        assert_eq!(rig.volume(), 0);
        assert_eq!(rig.player.volume(), 650);
        rig.at(350, 350);
        assert_eq!(rig.volume(), 325);
        rig.at(800, 800);
        assert_eq!(rig.volume(), 650);
        assert_eq!(rig.player.mode(), PlaybackMode::Playing);
    }

    #[test]
    fn pause_waits_for_the_fade_and_can_be_cancelled() {
        let mut rig = Rig::new("pause", Some(200_000));
        rig.open();
        rig.at(1_000, 1_000);
        rig.player.toggle_pause();
        rig.at(1_250, 1_250);
        assert!(rig.playing(), "пауза пока только затухание");
        assert!(!rig.player.paused());

        // Второе нажатие во время затухания возвращает громкость за in/2.
        rig.player.toggle_pause();
        rig.at(1_700, 1_700);
        assert_eq!(rig.volume(), 650);
        assert!(rig.playing());

        rig.player.toggle_pause();
        rig.at(2_300, 2_300);
        assert!(!rig.playing());
        assert!(rig.player.paused());
        assert_eq!(rig.player.mode(), PlaybackMode::Paused);

        // Продолжение — снова с тишины.
        rig.player.toggle_pause();
        assert!(rig.playing());
        assert_eq!(rig.volume(), 0);
    }

    #[test]
    fn end_of_track_fades_out_and_space_restarts() {
        let mut rig = Rig::new("end", Some(10_000));
        rig.open();
        rig.at(1_000, 7_000);
        assert_eq!(rig.volume(), 650);
        rig.at(2_000, 8_000); // до конца 2 с: затухание начинается
        rig.at(3_000, 9_000);
        assert_eq!(rig.volume(), 325);
        rig.at(4_000, 9_980);
        assert_eq!(rig.player.mode(), PlaybackMode::Finished);

        rig.player.toggle_pause();
        assert_eq!(rig.state.borrow().seeks, vec![0]);
        assert_eq!(rig.player.mode(), PlaybackMode::Playing);
    }

    #[test]
    fn loop_restarts_once_per_end() {
        let mut rig = Rig::new("loop", Some(10_000));
        rig.open();
        rig.player.toggle_loop();
        rig.at(1_000, 9_990);
        assert_eq!(rig.state.borrow().seeks, vec![0]);
        // Позиция ещё не сдвинулась: повторного перезапуска нет.
        rig.at(1_016, 9_990);
        assert_eq!(rig.state.borrow().seeks, vec![0]);
        rig.at(1_100, 100);
        rig.at(2_000, 9_995);
        assert_eq!(rig.state.borrow().seeks, vec![0, 0]);
    }

    #[test]
    fn unknown_duration_ends_when_the_decoder_runs_dry() {
        let mut rig = Rig::new("no-duration", None);
        rig.open();
        rig.at(1_000, 5_000);
        assert_eq!(rig.player.mode(), PlaybackMode::Playing);
        rig.state.borrow_mut().finished = true;
        assert_eq!(rig.player.mode(), PlaybackMode::Finished);
    }

    #[test]
    fn mute_keeps_the_user_volume() {
        let mut rig = Rig::new("mute", Some(200_000));
        rig.open();
        rig.at(1_000, 1_000);
        rig.player.toggle_mute();
        rig.at(1_200, 1_200);
        assert_eq!(rig.volume(), 0);
        assert_eq!(rig.player.volume(), 650);
        assert!(rig.player.muted());
        rig.player.change_volume(100);
        rig.at(1_400, 1_400);
        assert_eq!(rig.volume(), 0, "без звука громкость только запоминается");
        rig.player.toggle_mute();
        rig.at(1_600, 1_600);
        assert_eq!(rig.volume(), 750);
    }

    #[test]
    fn seek_clamps_and_keeps_pause() {
        let mut rig = Rig::new("seek", Some(10_000));
        rig.open();
        rig.player.seek(-5);
        rig.player.seek(50_000);
        assert_eq!(rig.state.borrow().seeks, vec![0, 9_999]);
        rig.at(500, 1_000);
        rig.player.toggle_pause();
        rig.at(1_000, 1_500);
        assert!(rig.player.paused());
        rig.player.seek(3_000);
        assert!(rig.player.paused());
        assert!(!rig.playing());
    }

    #[test]
    fn errors_reach_the_status_line() {
        let mut rig = Rig::new("errors", Some(10_000));
        let missing = rig.file.with_extension("missing.mp3");
        assert!(matches!(
            rig.player.open(&missing),
            Err(AudioError::MissingFile(_))
        ));
        assert!(rig.player.message().starts_with("Аудиофайл не найден"));

        rig.open();
        assert!(rig.player.message().is_empty());
        assert!(matches!(rig.player.open(&rig.file), Err(AudioError::Busy)));

        rig.player.close();
        rig.open();
        assert_eq!(rig.state.borrow().loads, 2);
    }

    #[test]
    fn lost_position_keeps_the_last_value() {
        let mut rig = Rig::new("position", Some(10_000));
        rig.open();
        rig.at(1_000, 4_000);
        rig.state.borrow_mut().position = None;
        for _ in 0..4 {
            assert_eq!(rig.player.position(), 4_000);
        }
        assert!(rig.player.message().is_empty());
        assert_eq!(rig.player.position(), 4_000);
        assert!(!rig.player.message().is_empty());
    }

    #[test]
    fn demo_uses_the_injected_clock() {
        let mut rig = Rig::new("demo", None);
        rig.player.start_demo(5_000);
        assert!(rig.player.demo());
        rig.now.set(rig.start + Duration::from_millis(1_500));
        assert_eq!(rig.player.position(), 1_500);
        rig.player.toggle_pause();
        assert_eq!(rig.player.mode(), PlaybackMode::Paused);
        rig.now.set(rig.start + Duration::from_millis(9_000));
        assert_eq!(rig.player.position(), 1_500);
        assert_eq!(rig.state.borrow().loads, 0, "демо не трогает звук");
    }

    #[test]
    fn volume_before_open_is_the_fade_target() {
        let mut rig = Rig::new("start-volume", Some(200_000));
        rig.player.set_volume(400);
        assert_eq!(rig.player.effective_volume(), 400);
        rig.open();
        rig.at(700, 700);
        assert_eq!(rig.volume(), 400);
    }

    #[test]
    fn pause_at_the_very_end_restarts_with_one_press() {
        let mut rig = Rig::new("pause-at-end", Some(10_000));
        rig.open();
        rig.at(1_000, 9_000); // до конца 1 с: затухание конца
        rig.player.toggle_pause();
        rig.at(1_600, 9_990); // затухание паузы кончилось у самого конца
        assert!(rig.player.paused());
        assert_eq!(rig.player.mode(), PlaybackMode::Finished);

        rig.player.toggle_pause();
        assert_eq!(rig.state.borrow().seeks, vec![0]);
        assert!(rig.playing());
        assert!(!rig.player.paused());
        assert_eq!(rig.player.mode(), PlaybackMode::Playing);
        rig.at(2_400, 800);
        assert_eq!(rig.volume(), 650);
    }

    #[test]
    fn unknown_duration_keeps_the_last_position_at_the_end() {
        let mut rig = Rig::new("no-duration-end", None);
        rig.open();
        rig.at(1_000, 5_000);
        {
            let mut state = rig.state.borrow_mut();
            state.finished = true;
            state.position = Some(0);
        }
        assert_eq!(rig.player.position(), 5_000);
    }
}
