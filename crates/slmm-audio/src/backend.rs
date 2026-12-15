//! Звуковой бэкенд плеера. Логика фейдов и паузы в `player.rs` знает только этот
//! трейт, поэтому проверяется без звуковой карты.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rodio::decoder::DecoderError;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player as Sink, Source};

use crate::AudioError;

pub trait Backend {
    /// Открывает файл на паузе и с нулевой громкостью. Возвращает длительность в мс,
    /// если декодер её знает.
    fn load(&mut self, path: &Path) -> Result<Option<i64>, AudioError>;
    fn play(&mut self);
    fn pause(&mut self);
    /// После конца трека тоже работает: файл открывается заново.
    fn seek(&mut self, ms: i64) -> Result<(), String>;
    /// Громкость 0–1000, как в настройках.
    fn set_volume(&mut self, volume: i32);
    /// `None` — позиция сейчас недоступна.
    fn position(&self) -> Option<i64>;
    /// Декодер доиграл до конца.
    fn finished(&self) -> bool;
    fn stop(&mut self);
}

/// Устройство открывается при первом `load`, а не в конструкторе: `--demo` и тесты
/// работают без звука. Дальше оно живёт до конца процесса.
#[derive(Default)]
pub struct RodioBackend {
    device: Option<MixerDeviceSink>,
    sink: Option<Sink>,
    path: Option<PathBuf>,
}

impl Backend for RodioBackend {
    fn load(&mut self, path: &Path) -> Result<Option<i64>, AudioError> {
        self.stop();
        let device = match self.device.take() {
            Some(device) => device,
            None => {
                let mut device = DeviceSinkBuilder::open_default_sink()
                    .map_err(|e| AudioError::NoDevice(e.to_string()))?;
                // Иначе rodio пишет в stderr при выходе и портит экран.
                device.log_on_drop(false);
                device
            }
        };
        let sink = Sink::connect_new(device.mixer());
        self.device = Some(device);
        sink.pause();
        sink.set_volume(0.0);
        let decoder = decode(path)?;
        let duration = decoder.total_duration().map(millis);
        sink.append(decoder);
        self.sink = Some(sink);
        self.path = Some(path.to_owned());
        Ok(duration)
    }

    fn play(&mut self) {
        if let Some(sink) = &self.sink {
            sink.play();
        }
    }

    fn pause(&mut self) {
        if let Some(sink) = &self.sink {
            sink.pause();
        }
    }

    fn seek(&mut self, ms: i64) -> Result<(), String> {
        let (Some(sink), Some(path)) = (&self.sink, &self.path) else {
            return Err("трек не открыт".into());
        };
        // Доигравший декодер уже удалён из очереди: перематывать нечего.
        if sink.empty() {
            sink.append(decode(path).map_err(|e| e.to_string())?);
        }
        let ms = u64::try_from(ms).unwrap_or(0);
        sink.try_seek(Duration::from_millis(ms))
            .map_err(|e| e.to_string())
    }

    fn set_volume(&mut self, volume: i32) {
        if let Some(sink) = &self.sink {
            sink.set_volume(gain(volume));
        }
    }

    fn position(&self) -> Option<i64> {
        self.sink.as_ref().map(|sink| millis(sink.get_pos()))
    }

    fn finished(&self) -> bool {
        self.sink.as_ref().is_some_and(Sink::empty)
    }

    fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.path = None;
    }
}

fn decode(path: &Path) -> Result<Decoder<BufReader<File>>, AudioError> {
    let display = || path.display().to_string();
    let open_error = |e: std::io::Error| AudioError::Open {
        path: display(),
        reason: e.to_string(),
    };
    let file = File::open(path).map_err(open_error)?;
    // Размер нужен для точной перемотки и длительности MP3 без заголовка Xing.
    let len = file.metadata().map_err(open_error)?.len();
    let mut builder = Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(len)
        .with_seekable(true);
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        builder = builder.with_hint(&extension.to_ascii_lowercase());
    }
    builder.build().map_err(|e| match e {
        DecoderError::UnrecognizedFormat => AudioError::UnsupportedFormat(display()),
        other => AudioError::Open {
            path: display(),
            reason: other.to_string(),
        },
    })
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// 0–1000 в множитель амплитуды. Квадрат, а не прямая: слух логарифмичен, и на
/// прямой верхняя половина шкалы звучит почти одинаково.
fn gain(volume: i32) -> f32 {
    let x = volume.clamp(0, 1_000) as f32 / 1_000.0;
    x * x
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    /// Тишина в WAV: 16 бит, моно, 8 кГц.
    fn write_wav(name: &str, ms: u32) -> PathBuf {
        let rate = 8_000u32;
        let data = rate * ms / 1_000 * 2;
        let mut bytes = Vec::with_capacity(44 + data as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&1u16.to_le_bytes()); // моно
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data.to_le_bytes());
        bytes.resize(44 + data as usize, 0);
        let path =
            std::env::temp_dir().join(format!("slmm-audio-{}-{name}.wav", std::process::id()));
        std::fs::write(&path, bytes).expect("временный WAV записан");
        path
    }

    #[test]
    fn wav_duration_comes_from_the_decoder() {
        let path = write_wav("duration", 1_500);
        let decoder = decode(&path).expect("WAV читается");
        let ms = decoder
            .total_duration()
            .map(millis)
            .expect("длительность известна");
        assert!((1_490..=1_510).contains(&ms), "{ms}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn garbage_is_not_played() {
        let path = std::env::temp_dir().join(format!("slmm-audio-{}-junk.mp3", std::process::id()));
        std::fs::write(&path, b"definitely not audio").expect("файл записан");
        let error = decode(&path).err().expect("мусор не декодируется");
        assert!(matches!(
            error,
            AudioError::UnsupportedFormat(_) | AudioError::Open { .. }
        ));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn gain_is_quadratic_and_clamped() {
        assert_eq!(gain(0), 0.0);
        assert_eq!(gain(1_000), 1.0);
        assert_eq!(gain(500), 0.25);
        assert_eq!(gain(-5), 0.0);
        assert_eq!(gain(5_000), 1.0);
    }

    /// Настоящее устройство. Без звука или с `SLMM_TEST_SKIP_AUDIO=1` тест пропускается.
    #[test]
    fn plays_and_restarts_after_the_end() {
        if std::env::var_os("SLMM_TEST_SKIP_AUDIO").is_some() {
            return;
        }
        let path = write_wav("device", 600);
        let mut backend = RodioBackend::default();
        match backend.load(&path) {
            Err(AudioError::NoDevice(reason)) => {
                eprintln!("пропущено: нет аудиоустройства ({reason})");
                return;
            }
            result => assert!(result.expect("WAV открылся").is_some()),
        }
        backend.play();
        sleep(Duration::from_millis(250));
        assert!(backend.position().unwrap_or(0) > 0);

        sleep(Duration::from_millis(1_000));
        assert!(backend.finished(), "трек доиграл");
        // После конца очередь пуста, но перемотка в начало запускает трек заново.
        backend.seek(0).expect("перезапуск");
        assert!(!backend.finished());
        backend.stop();
        let _ = std::fs::remove_file(path);
    }
}
