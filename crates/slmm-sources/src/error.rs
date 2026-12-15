//! Ошибки источников. Отдельный тип, чтобы интерфейс мог решить, что показать:
//! «трек закрыт», «нужен вход», «сервис ответил 429» — это разные сообщения.

use slmm_net::{HttpError, HttpErrorKind};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("источник неизвестен: {0}")]
    UnknownSource(String),

    #[error("ссылка не похожа на трек: {0}")]
    BadLink(String),

    /// Не ошибка сети: пункт очереди получает состояние «недоступен» и сам не
    /// повторяется.
    #[error("трек недоступен: {0}")]
    Unavailable(String),

    #[error("нужен вход в аккаунт")]
    Unauthorized,

    /// `seconds` — из `Retry-After`; `None`, если сервер срок не назвал.
    #[error("сервис просит подождать{}", wait_suffix(.seconds))]
    RateLimited { seconds: Option<u64> },

    #[error("текст не найден")]
    LyricsNotFound,

    #[error("сервис ответил непонятно: {0}")]
    BadResponse(String),

    #[error("{0}")]
    Network(HttpError),

    #[error("не удалось записать файл: {0}")]
    File(#[from] std::io::Error),

    #[error("нет источника случайных чисел: {0}")]
    Random(String),
}

fn wait_suffix(seconds: &Option<u64>) -> String {
    seconds.map(|s| format!(" {s} с")).unwrap_or_default()
}

impl From<HttpError> for SourceError {
    fn from(error: HttpError) -> Self {
        match (error.kind, error.status) {
            (HttpErrorKind::RateLimited, _) => Self::RateLimited {
                seconds: error.retry_after_ms.map(|ms| ms.div_ceil(1_000)),
            },
            (_, 401) => Self::Unauthorized,
            _ => Self::Network(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_stay_actionable() {
        assert_eq!(
            SourceError::Unauthorized.to_string(),
            "нужен вход в аккаунт"
        );
        assert_eq!(
            SourceError::RateLimited { seconds: Some(30) }.to_string(),
            "сервис просит подождать 30 с"
        );
        assert_eq!(
            SourceError::RateLimited { seconds: None }.to_string(),
            "сервис просит подождать"
        );
    }
}
