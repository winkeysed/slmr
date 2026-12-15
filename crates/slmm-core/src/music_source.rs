//! Модель внешнего источника: трек, состояние загрузки и реестр источников.
//!
//! Сам контракт источника (`trait MusicSource`) появится вместе с сетевыми
//! реализациями в `slmm-sources`: трейт и реализации должны жить рядом, иначе
//! ядро начнёт зависеть от сетевых ошибок. Здесь только данные, которые видят
//! очередь, экран и настройки.
//!
//! Порт `src/core/music_source.h`.

use crate::source_link::SourceKind;

/// Метаданные трека от внешнего источника. Поля совпадают с тем, что нужно
/// очереди и строке состояния загрузки.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceTrack {
    pub kind: SourceKind,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    /// 30-секундный превью, а не полный трек.
    pub preview: bool,
    pub artwork_url: String,
    /// Ссылка для атрибуции в интерфейсе.
    pub source_url: String,
}

/// Состояние загрузки внешнего трека. `Preview` и `MetadataOnly` — не ошибки:
/// у Spotify звука по API нет вовсе, у Deezer может быть только превью.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DownloadState {
    #[default]
    None,
    Queued,
    Downloading,
    Ready,
    Preview,
    MetadataOnly,
    Error,
    Unavailable,
}

impl DownloadState {
    /// Имя в `config.json`; строгое, без свободных вариантов.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Ready => "ready",
            Self::Preview => "preview",
            Self::MetadataOnly => "metadata",
            Self::Error => "error",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "none" => Some(Self::None),
            "queued" => Some(Self::Queued),
            "downloading" => Some(Self::Downloading),
            "ready" => Some(Self::Ready),
            "preview" => Some(Self::Preview),
            "metadata" => Some(Self::MetadataOnly),
            "error" => Some(Self::Error),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

/// Параметры поиска: сколько взять и откуда продолжить (курсор следующей
/// страницы).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSearchOptions {
    pub limit: usize,
    /// Пусто — первая страница.
    pub page: String,
}

impl Default for SourceSearchOptions {
    fn default() -> Self {
        Self {
            limit: 20,
            page: String::new(),
        }
    }
}

/// Результат страницы поиска. Пустой `next_page` — страниц больше нет.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceSearchResult {
    pub tracks: Vec<SourceTrack>,
    pub next_page: String,
}

/// Описание источника в реестре: включение, имя и место в интерфейсе.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRegistration {
    pub kind: SourceKind,
    pub name: String,
    pub enabled: bool,
}

/// Реестр описаний источников. Самого получения метаданных здесь нет: реестр
/// отвечает только на вопрос «какие источники показать и какие включены».
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceRegistry {
    items: Vec<SourceRegistration>,
}

impl SourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавляет источник или обновляет уже зарегистрированный с тем же видом.
    pub fn add(&mut self, kind: SourceKind, name: impl Into<String>, enabled: bool) {
        let name = name.into();
        if let Some(registration) = self.items.iter_mut().find(|item| item.kind == kind) {
            registration.name = name;
            registration.enabled = enabled;
            return;
        }
        self.items.push(SourceRegistration {
            kind,
            name,
            enabled,
        });
    }

    pub fn find(&self, kind: SourceKind) -> Option<&SourceRegistration> {
        self.items.iter().find(|item| item.kind == kind)
    }

    pub fn any_enabled(&self) -> bool {
        self.items.iter().any(|item| item.enabled)
    }

    pub fn all(&self) -> &[SourceRegistration] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Источники по умолчанию. Spotify выключен: по API у него только метаданные,
/// звука нет.
pub fn make_default_source_registry() -> SourceRegistry {
    let mut registry = SourceRegistry::new();
    registry.add(SourceKind::Local, "Локальные файлы", true);
    registry.add(SourceKind::Deezer, "Deezer", true);
    registry.add(SourceKind::Spotify, "Spotify", false);
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_registry_has_sources() {
        let registry = make_default_source_registry();
        assert_eq!(registry.len(), 3);
        assert!(!registry.is_empty());
        assert!(registry.any_enabled());

        let spotify = registry
            .find(SourceKind::Spotify)
            .expect("Spotify есть в реестре по умолчанию");
        assert!(!spotify.enabled);
        assert!(registry.find(SourceKind::Unknown).is_none());
        assert_eq!(DownloadState::Downloading.name(), "downloading");
    }

    #[test]
    fn registry_updates_existing_registration() {
        let mut registry = SourceRegistry::new();
        registry.add(SourceKind::Deezer, "Deezer", true);
        registry.add(SourceKind::Deezer, "Deezer (выкл)", false);

        assert_eq!(registry.len(), 1);
        let deezer = registry
            .find(SourceKind::Deezer)
            .expect("Deezer зарегистрирован");
        assert_eq!(deezer.name, "Deezer (выкл)");
        assert!(!deezer.enabled);
        assert!(!registry.any_enabled());
        assert_eq!(registry.all().len(), 1);
    }

    #[test]
    fn download_states_roundtrip_by_name() {
        for state in [
            DownloadState::None,
            DownloadState::Queued,
            DownloadState::Downloading,
            DownloadState::Ready,
            DownloadState::Preview,
            DownloadState::MetadataOnly,
            DownloadState::Error,
            DownloadState::Unavailable,
        ] {
            assert_eq!(DownloadState::from_name(state.name()), Some(state));
        }
        assert_eq!(DownloadState::from_name("nope"), None);
    }
}
