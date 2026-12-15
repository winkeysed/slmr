//! Ошибки аудио. Ни одна не завершает приложение: текст уходит в строку
//! состояния, плеер остаётся рабочим.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("Аудиофайл не найден: {0}")]
    MissingFile(String),

    #[error("Формат не поддерживается: {0}")]
    UnsupportedFormat(String),

    #[error("Не удалось открыть аудио «{path}»: {reason}")]
    Open { path: String, reason: String },

    #[error("Нет аудиоустройства: {0}")]
    NoDevice(String),

    #[error("Устройство уже открыто: сначала close()")]
    Busy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_name_the_problem() {
        assert_eq!(
            AudioError::MissingFile("a.mp3".into()).to_string(),
            "Аудиофайл не найден: a.mp3"
        );
        assert_eq!(
            AudioError::UnsupportedFormat("a.ogg".into()).to_string(),
            "Формат не поддерживается: a.ogg"
        );
    }
}
