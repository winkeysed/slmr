//! Журнал `slmm.log`. Пишет только `main`: воркер и экраны отдают текст событиями.
//!
//! Порт `core/log.h`. Свой маленький журнал вместо `log` + `simplelog`: один файл,
//! один поток, лишние зависимости не нужны. Токены сюда не пишутся.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Больше этого журнал не растёт: при запуске он начинается заново.
const MAX_LOG_BYTES: u64 = 1 << 20;

#[derive(Debug, Default)]
pub struct Logger {
    file: Option<File>,
}

impl Logger {
    /// Не открылся файл — журнал молча выключен: плеер работает и без него.
    pub fn open(path: &Path) -> Self {
        let too_big = std::fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES);
        let file = OpenOptions::new()
            .create(true)
            .append(!too_big)
            .write(true)
            .truncate(too_big)
            .open(path)
            .ok();
        Self { file }
    }

    pub fn info(&self, message: &str) {
        self.write("INFO", message);
    }

    pub fn warning(&self, message: &str) {
        self.write("WARN", message);
    }

    fn write(&self, level: &str, message: &str) {
        let Some(mut file) = self.file.as_ref() else {
            return;
        };
        let line = format!("{} {level:<5} {message}\n", timestamp());
        // Ошибка журнала не повод останавливать музыку.
        let _ = file.write_all(line.as_bytes());
    }
}

/// `2026-12-07 18:00:11Z` без сторонних крейтов времени.
fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    format_utc(seconds)
}

fn format_utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        rest / 3600,
        (rest / 60) % 60,
        rest % 60
    )
}

/// Дни от 1970-01-01 → дата по григорианскому календарю (алгоритм Хиннанта).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(format_utc(1_796_666_411), "2026-12-07 18:00:11Z");
    }

    #[test]
    fn closed_logger_is_silent() {
        let logger = Logger::default();
        assert!(logger.file.is_none());
        logger.info("никуда");
    }
}
