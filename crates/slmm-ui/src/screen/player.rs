//! Что экрану нужно от плеера.
//!
//! Экран работает через трейт, а не с `slmm_audio::Player` напрямую: так тесты
//! состояния и снимки кадра идут без звукового устройства и без `rodio`.
//! Реализация для настоящего плеера включается фичей `audio`.

/// Состояние воспроизведения для подписи в рамке.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayState {
    #[default]
    Idle,
    Playing,
    Paused,
    Finished,
    Failed,
}

impl PlayState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Playing => "PLAYING",
            Self::Paused => "PAUSED",
            Self::Finished => "FINISHED",
            Self::Failed => "ERROR",
            Self::Idle => "NO AUDIO",
        }
    }
}

/// Плеер глазами экрана. Время в миллисекундах, громкость 0..=1000.
pub trait PlayerControl {
    fn position(&mut self) -> i64;
    fn duration(&self) -> i64;
    fn state(&mut self) -> PlayState;
    fn volume(&self) -> i32;
    /// Громкость с учётом фейда и выключенного звука.
    fn effective_volume(&self) -> i32;
    fn muted(&self) -> bool;
    fn looped(&self) -> bool;
    fn demo(&self) -> bool;
    fn paused(&self) -> bool;
    /// Ошибка плеера для строки состояния; пусто — ошибки нет.
    fn message(&self) -> String;
    fn toggle_pause(&mut self);
    fn seek(&mut self, milliseconds: i64);
    fn change_volume(&mut self, delta: i32);
    fn set_volume(&mut self, value: i32);
    fn toggle_mute(&mut self);
    fn toggle_loop(&mut self);
}

#[cfg(feature = "audio")]
mod audio {
    use slmm_audio::{PlaybackMode, Player};

    use super::{PlayState, PlayerControl};

    impl PlayerControl for Player {
        fn position(&mut self) -> i64 {
            Player::position(self)
        }
        fn duration(&self) -> i64 {
            Player::duration(self)
        }
        fn state(&mut self) -> PlayState {
            match Player::mode(self) {
                PlaybackMode::Idle => PlayState::Idle,
                PlaybackMode::Playing => PlayState::Playing,
                PlaybackMode::Paused => PlayState::Paused,
                PlaybackMode::Finished => PlayState::Finished,
                PlaybackMode::Failed => PlayState::Failed,
            }
        }
        fn volume(&self) -> i32 {
            Player::volume(self)
        }
        fn effective_volume(&self) -> i32 {
            Player::effective_volume(self)
        }
        fn muted(&self) -> bool {
            Player::muted(self)
        }
        fn looped(&self) -> bool {
            Player::looped(self)
        }
        fn demo(&self) -> bool {
            Player::demo(self)
        }
        fn paused(&self) -> bool {
            Player::paused(self)
        }
        fn message(&self) -> String {
            Player::message(self).to_string()
        }
        fn toggle_pause(&mut self) {
            Player::toggle_pause(self);
        }
        fn seek(&mut self, milliseconds: i64) {
            Player::seek(self, milliseconds);
        }
        fn change_volume(&mut self, delta: i32) {
            Player::change_volume(self, delta);
        }
        fn set_volume(&mut self, value: i32) {
            Player::set_volume(self, value);
        }
        fn toggle_mute(&mut self) {
            Player::toggle_mute(self);
        }
        fn toggle_loop(&mut self) {
            Player::toggle_loop(self);
        }
    }
}
