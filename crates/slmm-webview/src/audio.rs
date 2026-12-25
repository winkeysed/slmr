//! Аудио-движок: декодирование в память, собственный `rodio::Source` с
//! управлением из Rust, DSP-цепочка и буфер визуализатора.

use crate::dsp::{DspChain, FxParams, VisualizerBuffer, WAVEFORM_SAMPLES};
use crate::opus;
use crate::settings::PlaybackTransition;
use rodio::{Decoder, DeviceSinkBuilder, Source};
use std::fs::File;
use std::io::{BufReader, Cursor, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const OUTPUT_RATE: u32 = 44_100;
const OUTPUT_CHANNELS: u16 = 2;
/// Кадров за один захват блокировки и одно обновление параметров DSP (~1,5 мс).
const BLOCK_FRAMES: usize = 64;
const DEVICE_STALL_SECONDS: u32 = 3;
const FADE_FRAMES: u32 = OUTPUT_RATE * 240 / 1_000;
const MIN_TRANSITION_SPEED: f32 = 0.25;

/// Декодированная дорожка: стерео f32 (L, R, L, R...) с исходной частотой.
pub struct TrackAudio {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl TrackAudio {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            return 0;
        }
        let duration = self.frames() as f64 * 1000.0 / self.sample_rate as f64;
        duration.max(0.0).round() as u64
    }
}

struct AudioShared {
    audio: Option<Arc<TrackAudio>>,
    position_frames: f64,
    playing: bool,
    fade_frames: u32,
    transition: PlaybackTransition,
    pause_progress: bool,
    speed: f32,
    volume: f32,
    muted: bool,
    fx: FxParams,
    generation: u64,
    finished: bool,
    visualizer: VisualizerBuffer,
}

impl Default for AudioShared {
    fn default() -> Self {
        Self {
            audio: None,
            position_frames: 0.0,
            playing: false,
            fade_frames: 0,
            transition: PlaybackTransition::default(),
            pause_progress: false,
            speed: 1.0,
            volume: 0.8,
            muted: false,
            fx: FxParams::default(),
            generation: 0,
            finished: false,
            visualizer: VisualizerBuffer::new(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct EngineSource {
    shared: Arc<Mutex<AudioShared>>,
    /// Растёт, пока устройство запрашивает звук, в том числе на паузе.
    heartbeat: Arc<AtomicU64>,
    dsp: DspChain,
    last_generation: u64,
    block: [f32; BLOCK_FRAMES * 2],
    cursor: usize,
}

impl EngineSource {
    fn new(shared: Arc<Mutex<AudioShared>>, heartbeat: Arc<AtomicU64>) -> Self {
        Self {
            shared,
            heartbeat,
            dsp: DspChain::new(OUTPUT_RATE),
            last_generation: 0,
            block: [0.0; BLOCK_FRAMES * 2],
            cursor: BLOCK_FRAMES * 2,
        }
    }

    fn render_block(&mut self) {
        self.heartbeat.fetch_add(1, Ordering::Relaxed);
        self.block.fill(0.0);
        self.cursor = 0;

        let mut guard = lock(&self.shared);
        let shared = &mut *guard;
        if shared.generation != self.last_generation {
            self.last_generation = shared.generation;
            self.dsp = DspChain::new(OUTPUT_RATE);
            shared.visualizer.clear();
        }
        if !shared.playing && shared.fade_frames == 0 {
            return;
        }
        let Some(audio) = shared.audio.as_ref() else {
            return;
        };
        let total_frames = audio.frames();
        let total = total_frames as f64;
        let speed = if shared.speed.is_finite() {
            shared.speed.max(0.01) as f64
        } else {
            1.0
        };
        let step = audio.sample_rate.max(1) as f64 / OUTPUT_RATE as f64 * speed;
        let gain = if shared.muted || !shared.volume.is_finite() {
            0.0
        } else {
            shared.volume.clamp(0.0, 1.0)
        };
        self.dsp.update(shared.fx, BLOCK_FRAMES);

        for output in self.block.chunks_exact_mut(2) {
            let position = shared.position_frames;
            if position >= total {
                if shared.playing {
                    shared.finished = true;
                } else {
                    shared.pause_progress = true;
                }
                shared.fade_frames = 0;
                break;
            }
            let index = (position as usize).min(total_frames - 1);
            let fraction = (position - index as f64) as f32;
            let base = index * 2;
            let next = (index + 1).min(total_frames - 1) * 2;
            let sample = |channel: usize| {
                let from = audio.samples[base + channel];
                from + (audio.samples[next + channel] - from) * fraction
            };
            // Реверс перехода начинается с текущего уровня, даже при быстрых нажатиях.
            let fade = shared.fade_frames as f32 / FADE_FRAMES as f32;
            let envelope = fade * fade * (3.0 - 2.0 * fade);
            let speed_factor = match shared.transition {
                PlaybackTransition::VolumeVar => 1.0,
                PlaybackTransition::SpeedVar => MIN_TRANSITION_SPEED
                    + (1.0 - MIN_TRANSITION_SPEED) * envelope,
            };
            let (left, right) = self.dsp.process_frame(sample(0), sample(1));
            shared.position_frames = (position + step * f64::from(speed_factor)).min(total);
            shared.visualizer.push(&[(left + right) * 0.5 * envelope]);
            output[0] = left * gain * envelope;
            output[1] = right * gain * envelope;
            if shared.playing {
                shared.fade_frames = (shared.fade_frames + 1).min(FADE_FRAMES);
            } else {
                shared.fade_frames -= 1;
                if shared.fade_frames == 0 {
                    shared.pause_progress = true;
                    break;
                }
            }
        }
    }
}

impl Iterator for EngineSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.block.len() {
            self.render_block();
        }
        let sample = self.block[self.cursor];
        self.cursor += 1;
        Some(sample)
    }
}

impl Source for EngineSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::new(OUTPUT_CHANNELS).expect("output channels are non-zero")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(OUTPUT_RATE).expect("output rate is non-zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Потокобезопасная обёртка над аудио-состоянием и фоновым устройством вывода.
#[derive(Clone)]
pub struct AudioEngine {
    shared: Arc<Mutex<AudioShared>>,
    device_active: Arc<AtomicBool>,
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(AudioShared::default())),
            device_active: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Держит системное устройство открытым в отдельном потоке и открывает его
    /// заново, если оно пропало. Без устройства позиция идёт по часам в `tick`.
    pub fn start_device(&self) {
        let shared = self.shared.clone();
        let device_active = self.device_active.clone();
        std::thread::spawn(move || {
            loop {
                if let Ok(mut sink) = DeviceSinkBuilder::open_default_sink() {
                    sink.log_on_drop(false);
                    let heartbeat = Arc::new(AtomicU64::new(0));
                    sink.mixer()
                        .add(EngineSource::new(shared.clone(), heartbeat.clone()));
                    device_active.store(true, Ordering::Release);
                    let mut last = 0;
                    let mut stalled = 0;
                    while stalled < DEVICE_STALL_SECONDS {
                        std::thread::sleep(Duration::from_secs(1));
                        let current = heartbeat.load(Ordering::Relaxed);
                        stalled = if current == last { stalled + 1 } else { 0 };
                        last = current;
                    }
                    device_active.store(false, Ordering::Release);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    pub fn device_active(&self) -> bool {
        self.device_active.load(Ordering::Acquire)
    }

    pub fn load(&self, audio: Option<Arc<TrackAudio>>, playing: bool) {
        let mut shared = lock(&self.shared);
        let has_audio = audio.is_some();
        shared.audio = audio;
        shared.position_frames = 0.0;
        shared.finished = false;
        shared.playing = playing && has_audio;
        shared.fade_frames = 0;
        shared.pause_progress = false;
        shared.generation = shared.generation.wrapping_add(1);
        shared.visualizer.clear();
    }

    pub fn set_playing(&self, playing: bool) {
        let mut shared = lock(&self.shared);
        shared.playing = playing && shared.audio.is_some();
        if shared.playing && shared.position_frames >= self.total_frames(&shared) {
            shared.position_frames = 0.0;
            shared.fade_frames = 0;
            shared.finished = false;
            shared.generation = shared.generation.wrapping_add(1);
        }
    }

    pub fn set_playback_transition(&self, transition: PlaybackTransition) {
        lock(&self.shared).transition = transition;
    }

    pub fn take_pause_progress(&self) -> bool {
        std::mem::take(&mut lock(&self.shared).pause_progress)
    }

    pub fn set_speed(&self, speed: f32) {
        lock(&self.shared).speed = if speed.is_finite() { speed.max(0.01) } else { 1.0 };
    }

    pub fn set_output(&self, volume: f32, muted: bool, fx: FxParams) {
        let mut shared = lock(&self.shared);
        shared.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.8 };
        shared.muted = muted;
        shared.fx = fx;
    }

    pub fn position_ms(&self) -> u64 {
        let shared = lock(&self.shared);
        let Some(audio) = shared.audio.as_ref() else {
            return 0;
        };
        if audio.sample_rate == 0 {
            return 0;
        }
        (shared.position_frames * 1000.0 / audio.sample_rate as f64)
            .max(0.0)
            .round() as u64
    }

    pub fn duration_ms(&self) -> Option<u64> {
        let shared = lock(&self.shared);
        shared.audio.as_ref().map(|audio| audio.duration_ms())
    }

    pub fn seek_ms(&self, position_ms: u64) {
        let mut shared = lock(&self.shared);
        let Some(audio) = shared.audio.as_ref() else {
            return;
        };
        let total = audio.frames() as f64;
        let rate = audio.sample_rate.max(1) as f64;
        let target = (position_ms as f64 * rate / 1000.0).clamp(0.0, total);
        shared.position_frames = target;
        shared.finished = false;
        shared.generation = shared.generation.wrapping_add(1);
        shared.visualizer.clear();
    }

    pub fn is_playing(&self) -> bool {
        lock(&self.shared).playing
    }

    pub fn is_finished(&self) -> bool {
        lock(&self.shared).finished
    }

    pub fn clear_finished(&self) {
        lock(&self.shared).finished = false;
    }

    /// Продвигает позицию по настенным часам, если аудиоустройство не открыто.
    pub fn advance_without_device(&self, elapsed: Duration) {
        if self.device_active() || elapsed.is_zero() {
            return;
        }
        let mut shared = lock(&self.shared);
        if !shared.playing {
            if shared.fade_frames != 0 {
                shared.fade_frames = 0;
                shared.pause_progress = true;
            }
            return;
        }
        if shared.finished {
            return;
        }
        let Some(audio) = shared.audio.as_ref() else {
            return;
        };
        let total = audio.frames() as f64;
        let rate = audio.sample_rate.max(1) as f64;
        let speed = if shared.speed.is_finite() {
            shared.speed.max(0.01) as f64
        } else {
            1.0
        };
        let advance = elapsed.as_secs_f64() * rate * speed;
        shared.position_frames = (shared.position_frames + advance).min(total);
        if shared.position_frames >= total {
            shared.finished = true;
        }
    }

    pub fn visualizer_samples(&self) -> [f32; WAVEFORM_SAMPLES] {
        lock(&self.shared).visualizer.latest()
    }

    pub fn clear_visualizer(&self) {
        lock(&self.shared).visualizer.clear();
    }

    fn total_frames(&self, shared: &AudioShared) -> f64 {
        shared
            .audio
            .as_ref()
            .map(|audio| audio.frames() as f64)
            .unwrap_or(0.0)
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Сводит один кадр любой раскладки к паре L, R.
pub(crate) fn push_stereo(samples: &mut Vec<f32>, frame: &[f32]) {
    let left = frame[0];
    let right = match frame.len() {
        1 => left,
        2 => frame[1],
        channels => frame[1..].iter().sum::<f32>() / (channels - 1) as f32,
    };
    samples.push(left);
    samples.push(right);
}

/// Полностью декодирует поддерживаемый файл в стерео-буфер.
pub fn decode_audio_file(path: &Path) -> Result<TrackAudio, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    if opus::is_opus(&bytes) {
        return opus::decode(&bytes);
    }
    let decoder = Decoder::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let sample_rate = decoder.sample_rate().get();
    let channels = decoder.channels().get() as usize;
    if channels == 0 {
        return Err("Audio stream has no channels".to_owned());
    }

    let mut samples = Vec::with_capacity(decoder.size_hint().0.saturating_mul(2));
    let mut frame = vec![0.0_f32; channels];
    let mut channel_index = 0usize;
    for sample in decoder {
        frame[channel_index] = if sample.is_finite() { sample } else { 0.0 };
        channel_index += 1;
        if channel_index == channels {
            push_stereo(&mut samples, &frame);
            channel_index = 0;
        }
    }
    if samples.is_empty() {
        return Err("Audio file contains no samples".to_owned());
    }
    Ok(TrackAudio {
        samples,
        sample_rate: sample_rate.max(1),
    })
}

/// Читает длительность из заголовка без полного декодирования.
pub fn probe_duration_ms(path: &Path) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    if let Some(duration) = opus::probe_duration_ms(&mut file) {
        return Some(duration);
    }
    file.rewind().ok()?;
    let decoder = Decoder::new(BufReader::new(file)).ok()?;
    let duration = decoder.total_duration()?;
    let millis = duration.as_millis().min(u128::from(u64::MAX)) as u64;
    Some(millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn decode_stereo_and_interpolated_source_resamples() {
        let sample_rate = 8_000u32;
        let seconds = 1usize;
        let frames = sample_rate as usize * seconds;
        let mut bytes = Vec::new();
        let data_len = (frames * 2) as u32;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for index in 0..frames {
            let sample = ((index as f32 / sample_rate as f32 * 440.0 * std::f32::consts::TAU).sin()
                * 10_000.0) as i16;
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let path = std::env::temp_dir().join(format!(
            "slmr-audio-decode-{}.wav",
            std::process::id()
        ));
        let mut file = File::create(&path).unwrap();
        file.write_all(&bytes).unwrap();
        drop(file);

        let audio = decode_audio_file(&path).unwrap();
        assert_eq!(audio.sample_rate, sample_rate);
        assert_eq!(audio.frames(), frames);
        assert_eq!(audio.duration_ms(), 1000);
        assert_eq!(probe_duration_ms(&path), Some(1000));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn headless_tick_advances_and_finishes_track() {
        let path = std::env::temp_dir().join(format!(
            "slmr-audio-engine-{}.wav",
            std::process::id()
        ));
        // 8000 Hz mono 0.5 s of silence.
        let sample_rate = 8_000u32;
        let frames = sample_rate as usize / 2;
        let data_len = (frames * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(&vec![0u8; data_len as usize]);
        std::fs::write(&path, bytes).unwrap();
        let audio = Arc::new(decode_audio_file(&path).unwrap());
        let _ = std::fs::remove_file(path);

        let engine = AudioEngine::new();
        engine.load(Some(audio), true);
        engine.advance_without_device(Duration::from_millis(250));
        assert!((engine.position_ms() as i64 - 250).abs() <= 1);
        assert!(!engine.is_finished());
        engine.advance_without_device(Duration::from_millis(500));
        assert_eq!(engine.position_ms(), 500);
        assert!(engine.is_finished());
        engine.seek_ms(100);
        assert!(!engine.is_finished());
        assert_eq!(engine.position_ms(), 100);
    }

    #[test]
    fn play_and_pause_ramp_volume_and_optionally_speed() {
        for transition in [PlaybackTransition::VolumeVar, PlaybackTransition::SpeedVar] {
            let engine = AudioEngine::new();
            engine.set_playback_transition(transition);
            engine.load(Some(Arc::new(TrackAudio {
                samples: vec![0.5; FADE_FRAMES as usize * 16],
                sample_rate: OUTPUT_RATE,
            })), true);
            let mut source = EngineSource::new(engine.shared.clone(), Arc::new(AtomicU64::new(0)));
            let frames = (FADE_FRAMES as usize).div_ceil(BLOCK_FRAMES) * BLOCK_FRAMES;
            let intro: Vec<_> = source.by_ref().take(frames * 2).collect();
            assert_eq!(intro[0], 0.0);
            assert!(intro[intro.len() - 1] > 0.3);
            let position = lock(&engine.shared).position_frames;
            match transition {
                PlaybackTransition::VolumeVar => assert_eq!(position, frames as f64),
                PlaybackTransition::SpeedVar => assert!(position < frames as f64 * 0.75),
            }
            engine.set_playing(false);
            assert!(!engine.is_playing());
            let outro: Vec<_> = source.by_ref().take(frames * 2).collect();
            assert!(outro[0] > 0.3);
            assert_eq!(outro[outro.len() - 1], 0.0);
            assert!(engine.take_pause_progress());
            assert!(!engine.take_pause_progress());
            let stopped = engine.position_ms();
            assert!(source.by_ref().take(BLOCK_FRAMES * 2).all(|sample| sample == 0.0));
            assert_eq!(engine.position_ms(), stopped);
            engine.set_playing(true);
            assert_eq!(source.next(), Some(0.0));
        }
    }

    #[test]
    fn source_renders_blocks_applies_volume_and_reports_the_end() {
        let engine = AudioEngine::new();
        let audio = TrackAudio {
            samples: vec![0.5; 200],
            sample_rate: OUTPUT_RATE,
        };
        engine.set_output(0.5, false, FxParams::default());
        engine.load(Some(Arc::new(audio)), true);
        lock(&engine.shared).fade_frames = FADE_FRAMES;
        let heartbeat = Arc::new(AtomicU64::new(0));
        let mut source = EngineSource::new(engine.shared.clone(), heartbeat.clone());

        let first: Vec<f32> = source.by_ref().take(BLOCK_FRAMES * 2).collect();
        assert!(first.iter().any(|sample| sample.abs() > 0.1));
        assert!(first.iter().all(|sample| sample.abs() < 0.5));
        assert_eq!(lock(&engine.shared).position_frames, BLOCK_FRAMES as f64);
        assert!(!engine.is_finished());

        let second: Vec<f32> = source.by_ref().take(BLOCK_FRAMES * 2).collect();
        assert!(second[72..].iter().all(|sample| *sample == 0.0));
        assert!(engine.is_finished());
        assert_eq!(heartbeat.load(Ordering::Relaxed), 2);

        engine.set_playing(false);
        assert!(source.take(BLOCK_FRAMES * 2).all(|sample| sample == 0.0));
        assert_eq!(heartbeat.load(Ordering::Relaxed), 3);
    }
}
