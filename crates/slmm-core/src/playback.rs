//! Часы воспроизведения без аудиоустройства и плавная громкость. У обоих
//! классов часы подменяются, поэтому поведение проверяется без ожидания и без
//! звука.
//!
//! Порт `src/core/playback.h`. Время внутри — миллисекунды, как во всём ядре.

use std::time::Instant;

/// Источник времени. `Box`, а не параметр типа: таймер и фейдер не должны
/// заражать своей обобщённостью остальной код.
type Clock = Box<dyn Fn() -> Instant>;

fn elapsed_ms(now: Instant, anchor: Instant) -> i64 {
    // Часы могут уйти назад (перевод времени, подмена в тестах): тогда прошло
    // ноль, а не отрицательная длительность и не паника.
    i64::try_from(now.saturating_duration_since(anchor).as_millis()).unwrap_or(i64::MAX)
}

/// Демо-таймер: позиция считается от момента старта, а не накапливается кадрами.
/// Поэтому пропущенный кадр или сон системы не растягивают трек.
pub struct DemoTimer {
    duration: i64,
    base: i64,
    paused: bool,
    anchor: Instant,
    clock: Clock,
}

impl DemoTimer {
    /// Длительность по умолчанию — та же, что у C++-версии.
    pub const DEFAULT_DURATION_MS: i64 = 275_000;

    pub fn new(duration_ms: i64) -> Self {
        Self::with_clock(duration_ms, Instant::now)
    }

    /// Часы задаются снаружи: так тесты двигают время вручную.
    pub fn with_clock(duration_ms: i64, clock: impl Fn() -> Instant + 'static) -> Self {
        let clock: Clock = Box::new(clock);
        let anchor = clock();
        Self {
            duration: duration_ms,
            base: 0,
            paused: false,
            anchor,
            clock,
        }
    }

    pub fn start(&mut self) {
        self.base = 0;
        self.paused = false;
        self.anchor = (self.clock)();
    }

    pub fn seek(&mut self, milliseconds: i64) {
        self.base = milliseconds.clamp(0, self.duration.max(0));
        self.anchor = (self.clock)();
    }

    /// Конец записи: повторное нажатие паузы перезапускает трек.
    pub fn toggle_pause(&mut self) {
        if self.finished() {
            self.seek(0);
            self.paused = false;
            return;
        }
        if self.paused {
            self.anchor = (self.clock)();
            self.paused = false;
        } else {
            self.base = self.position();
            self.paused = true;
        }
    }

    /// Вызывается после сна или приостановки ОС: позиция не прыгает.
    pub fn rebase(&mut self) {
        if self.paused {
            return;
        }
        self.base = self.position();
        self.anchor = (self.clock)();
    }

    pub fn position(&self) -> i64 {
        if self.paused {
            return self.base;
        }
        let elapsed = elapsed_ms((self.clock)(), self.anchor);
        self.base
            .saturating_add(elapsed)
            .clamp(0, self.duration.max(0))
    }

    pub fn duration(&self) -> i64 {
        self.duration
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn finished(&self) -> bool {
        self.position() >= self.duration
    }
}

impl Default for DemoTimer {
    fn default() -> Self {
        Self::new(Self::DEFAULT_DURATION_MS)
    }
}

/// Шаги перемотки в порядке обхода клавишами `[` и `]`: 1 → 5 → 10 → 30 → 1 с.
pub const SEEK_STEPS_MS: [i64; 4] = [1_000, 5_000, 10_000, 30_000];

/// Следующий шаг по кругу. Неизвестное текущее значение начинает с первого.
pub fn next_seek_step(current_ms: i64, direction: i32) -> i64 {
    let count = SEEK_STEPS_MS.len();
    let index = SEEK_STEPS_MS
        .iter()
        .position(|step| *step == current_ms)
        .unwrap_or(0);
    let offset = if direction >= 0 { 1 } else { count - 1 };
    SEEK_STEPS_MS[(index + offset) % count]
}

/// Клавиши 1–9: 1 — 10 %, 9 — 90 % трека (0 занят экраном источников).
/// Неизвестная длительность — только старт.
pub fn percent_position(duration_ms: i64, digit: i32) -> i64 {
    if duration_ms <= 0 {
        return 0;
    }
    let digit = i64::from(digit.clamp(0, 9));
    duration_ms.saturating_mul(digit) / 10
}

/// Линейный переход громкости 0–1000. Значение считается от времени, поэтому
/// кадр не обязан приходить с фиксированным шагом.
pub struct Fader {
    clock: Clock,
    start: Instant,
    from: i32,
    target: i32,
    duration: i64,
}

impl Fader {
    pub fn new(value: i32) -> Self {
        Self::with_clock(value, Instant::now)
    }

    pub fn with_clock(value: i32, clock: impl Fn() -> Instant + 'static) -> Self {
        let clock: Clock = Box::new(clock);
        let start = clock();
        let value = Self::clamp_value(value);
        Self {
            clock,
            start,
            from: value,
            target: value,
            duration: 0,
        }
    }

    /// Мгновенная установка: тишина при открытии и на паузе.
    pub fn jump(&mut self, value: i32) {
        self.from = Self::clamp_value(value);
        self.target = self.from;
        self.duration = 0;
        self.start = (self.clock)();
    }

    /// Плавный переход от текущего значения к цели.
    pub fn ramp_to(&mut self, target: i32, duration_ms: i64) {
        self.from = self.value();
        self.target = Self::clamp_value(target);
        self.start = (self.clock)();
        self.duration = duration_ms.max(0);
        if self.duration == 0 {
            self.from = self.target;
        }
    }

    pub fn value(&self) -> i32 {
        if self.duration <= 0 {
            return self.target;
        }
        let elapsed = elapsed_ms((self.clock)(), self.start);
        if elapsed >= self.duration {
            return self.target;
        }
        if elapsed <= 0 {
            return self.from;
        }
        let ratio = elapsed as f64 / self.duration as f64;
        let delta = f64::from(self.target - self.from) * ratio;
        self.from + delta.round() as i32
    }

    pub fn target(&self) -> i32 {
        self.target
    }

    pub fn finished(&self) -> bool {
        self.value() == self.target
    }

    /// Громкость живёт в 0–1000, как в настройках.
    pub const fn clamp_value(value: i32) -> i32 {
        if value < 0 {
            0
        } else if value > 1_000 {
            1_000
        } else {
            value
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Ручные часы: время двигает только тест.
    fn manual_clock() -> (Rc<Cell<Instant>>, impl Fn() -> Instant + 'static) {
        let now = Rc::new(Cell::new(Instant::now()));
        let clock = {
            let now = Rc::clone(&now);
            move || now.get()
        };
        (now, clock)
    }

    #[test]
    fn timer_advances_and_pauses() {
        let (now, clock) = manual_clock();
        let start = now.get();
        let mut timer = DemoTimer::with_clock(1_000, clock);
        timer.start();
        assert_eq!(timer.position(), 0);

        now.set(start + Duration::from_millis(250));
        assert_eq!(timer.position(), 250);

        timer.toggle_pause();
        assert!(timer.paused());
        now.set(start + Duration::from_millis(750));
        assert_eq!(timer.position(), 250);

        timer.toggle_pause();
        now.set(start + Duration::from_millis(850));
        assert_eq!(timer.position(), 350);
        assert!(!timer.paused());
    }

    #[test]
    fn timer_clamps_and_restarts() {
        let (now, clock) = manual_clock();
        let start = now.get();
        let mut timer = DemoTimer::with_clock(1_000, clock);
        timer.start();
        now.set(start + Duration::from_millis(5_000));
        assert_eq!(timer.position(), 1_000);
        assert!(timer.finished());

        timer.toggle_pause(); // конец записи: повторное нажатие начинает заново
        assert_eq!(timer.position(), 0);
        assert!(!timer.paused());
    }

    #[test]
    fn timer_rebases_after_sleep() {
        let (now, clock) = manual_clock();
        let start = now.get();
        let mut timer = DemoTimer::with_clock(60_000, clock);
        timer.start();
        now.set(start + Duration::from_millis(5_100));
        timer.rebase();
        assert_eq!(timer.position(), 5_100);
        now.set(start + Duration::from_millis(5_200));
        assert_eq!(timer.position(), 5_200);
    }

    #[test]
    fn fader_ramps_to_target() {
        let (now, clock) = manual_clock();
        let start = now.get();
        let mut fader = Fader::with_clock(0, clock);
        fader.ramp_to(1_000, 100);
        assert_eq!(fader.value(), 0);

        now.set(start + Duration::from_millis(50));
        assert_eq!(fader.value(), 500);

        now.set(start + Duration::from_millis(110));
        assert_eq!(fader.value(), 1_000);
        assert!(fader.finished());
    }

    #[test]
    fn fader_retargets_from_current_value() {
        let (now, clock) = manual_clock();
        let start = now.get();
        let mut fader = Fader::with_clock(0, clock);
        fader.ramp_to(1_000, 100);
        now.set(start + Duration::from_millis(50));
        fader.ramp_to(0, 100);
        assert_eq!(fader.value(), 500);

        now.set(start + Duration::from_millis(100));
        assert_eq!(fader.value(), 250);

        now.set(start + Duration::from_millis(160));
        assert_eq!(fader.value(), 0);
    }

    #[test]
    fn fader_jumps_and_clamps() {
        let (_, clock) = manual_clock();
        let mut fader = Fader::with_clock(650, clock);
        assert_eq!(fader.value(), 650);

        fader.jump(0);
        assert_eq!(fader.value(), 0);
        assert!(fader.finished());

        fader.jump(5_000);
        assert_eq!(fader.value(), 1_000);

        fader.jump(-10);
        assert_eq!(fader.value(), 0);

        fader.ramp_to(700, 0);
        assert_eq!(fader.value(), 700);
    }

    #[test]
    fn seek_steps_cycle_in_both_directions() {
        assert_eq!(next_seek_step(1_000, 1), 5_000);
        assert_eq!(next_seek_step(30_000, 1), 1_000); // 30 с → 1 с
        assert_eq!(next_seek_step(1_000, -1), 30_000); // 1 с → 30 с
        assert_eq!(next_seek_step(5_000, -1), 1_000);
        assert_eq!(next_seek_step(1_234, 1), 5_000); // неизвестный шаг считается первым
    }

    #[test]
    fn percent_jump_maps_digits_to_position() {
        assert_eq!(percent_position(200_000, 0), 0);
        assert_eq!(percent_position(200_000, 3), 60_000);
        assert_eq!(percent_position(200_000, 9), 180_000);
        assert_eq!(percent_position(0, 5), 0);
        assert_eq!(percent_position(-1_000, 5), 0);
    }
}
