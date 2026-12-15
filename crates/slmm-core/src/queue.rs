//! Модель очереди: пункт — локальный файл или внешний трек. Источник, id,
//! метаданные и состояние загрузки лежат рядом, поэтому очередь целиком
//! переживает перезапуск через `config.json`.
//!
//! Порт `src/core/queue.h`. Курсор — `Option<usize>`: `None` вместо `-1`, чтобы
//! неверный индекс было невозможно случайно использовать.

use serde_json::Value;

use crate::json::{get_bool, get_int, get_int_clamped, get_string, number, object, section, text};
use crate::music_source::{DownloadState, SourceTrack};
use crate::source_link::SourceKind;

/// Пункт очереди. Поля намеренно повторяют `config.json`: очередь — это и
/// модель, и сохранённое состояние.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueItem {
    pub source: SourceKind,
    /// Путь к файлу или id внешнего трека.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: i64,
    pub preview: bool,
    pub state: DownloadState,
    /// 0–100, для строки «скачивание 43 %».
    pub progress: i32,
    /// Текст при `DownloadState::Error`.
    pub error: String,
    /// Ссылка для атрибуции.
    pub source_url: String,
    /// Скачанный файл в кэше. Пусто — внешний трек ещё не на диске; локальному
    /// пункту поле не нужно, у него путь уже в `id`.
    pub path: String,
}

impl Default for QueueItem {
    /// Пустой пункт — локальный: так очередь, прочитанная из файла без поля
    /// `source`, не превращается в «неизвестный источник».
    fn default() -> Self {
        Self {
            source: SourceKind::Local,
            id: String::new(),
            title: String::new(),
            artist: String::new(),
            duration_ms: 0,
            preview: false,
            state: DownloadState::None,
            progress: 0,
            error: String::new(),
            source_url: String::new(),
            path: String::new(),
        }
    }
}

impl QueueItem {
    pub fn is_local(&self) -> bool {
        self.source == SourceKind::Local
    }

    pub fn is_external(&self) -> bool {
        !self.is_local()
    }

    /// Звук уже лежит на диске: локальный файл или скачанный внешний. Само
    /// существование файла проверяет вызывающий код.
    pub fn playable(&self) -> bool {
        self.is_local() || !self.path.is_empty()
    }

    /// Состояние загрузки человеческим текстом. Пустая строка — у пункта нет
    /// отдельного состояния: локальный файл уже на диске.
    pub fn status_text(&self) -> String {
        match self.state {
            DownloadState::None => String::new(),
            DownloadState::Queued => "queued".to_owned(),
            DownloadState::Downloading => {
                format!("downloading {}%", self.progress.clamp(0, 100))
            }
            DownloadState::Ready => {
                if self.is_external() {
                    "cached".to_owned()
                } else {
                    String::new()
                }
            }
            DownloadState::Preview => "preview 30 s".to_owned(),
            DownloadState::MetadataOnly => "metadata only".to_owned(),
            DownloadState::Error => {
                let reason = if self.error.is_empty() {
                    "unknown".to_owned()
                } else {
                    short_text(&self.error, SHORT_TEXT_LIMIT)
                };
                format!("error: {reason}")
            }
            DownloadState::Unavailable => "unavailable".to_owned(),
        }
    }
}

/// Сколько символов текста ошибки помещается в строку очереди.
const SHORT_TEXT_LIMIT: usize = 48;

/// Одна строка разумной длины: переводы строк заменяются пробелами, хвост
/// обрезается. Режем по символам, а не по байтам, чтобы не разорвать букву.
fn short_text(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    let mut out = String::with_capacity(text.len().min(limit * 4));
    for symbol in text.chars().take(limit) {
        out.push(if matches!(symbol, '\n' | '\r' | '\t') {
            ' '
        } else {
            symbol
        });
    }
    if count > limit {
        out.push_str("...");
    }
    out
}

/// Плашка источника в очереди и поиске. Строки живут в ядре, потому что их
/// видят и экран, и тесты: интерфейс не должен придумывать свой словарь.
pub const fn queue_badge(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Local => "[файл]",
        SourceKind::Deezer => "[DZ]",
        SourceKind::Spotify => "[SP]",
        SourceKind::Unknown => "[?]",
    }
}

/// Пункт для локального файла: он уже на диске, поэтому состояние `Ready`.
pub fn local_queue_item(
    path: impl Into<String>,
    title: impl Into<String>,
    artist: impl Into<String>,
) -> QueueItem {
    QueueItem {
        source: SourceKind::Local,
        id: path.into(),
        title: title.into(),
        artist: artist.into(),
        state: DownloadState::Ready,
        ..QueueItem::default()
    }
}

/// Пункт из метаданных внешнего трека. У Spotify звука нет вовсе, у остальных
/// это либо полный трек в очереди, либо превью.
pub fn track_queue_item(track: &SourceTrack) -> QueueItem {
    let state = if track.kind == SourceKind::Spotify {
        DownloadState::MetadataOnly
    } else if track.preview {
        DownloadState::Preview
    } else {
        DownloadState::Queued
    };
    QueueItem {
        source: track.kind,
        id: track.id.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        duration_ms: track.duration_ms,
        preview: track.preview,
        state,
        source_url: track.source_url.clone(),
        ..QueueItem::default()
    }
}

/// Очередь с курсором. Владелец один — экран или плеер, — поэтому никаких
/// блокировок и общих ссылок здесь нет.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Queue {
    items: Vec<QueueItem>,
    selected: Option<usize>,
}

impl Queue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut [QueueItem] {
        &mut self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Ставит курсор; индекс вне списка снимает выделение.
    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index.filter(|&index| index < self.items.len());
    }

    pub fn add(&mut self, item: QueueItem) {
        self.items.push(item);
        if self.selected.is_none() {
            self.selected = Some(0);
        }
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        self.items.remove(index);
        if let Some(selected) = self.selected {
            if selected > index {
                self.selected = Some(selected - 1);
            }
        }
        if self.items.is_empty() {
            self.selected = None;
        } else if self.selected.is_none() {
            self.selected = Some(0);
        } else if let Some(selected) = self.selected {
            if selected >= self.items.len() {
                self.selected = Some(self.items.len() - 1);
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.selected = None;
    }

    /// Переставляет пункт. Курсор едет вместе с выбранным пунктом, а не
    /// остаётся на старом месте.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        let len = self.items.len();
        if from >= len || to >= len {
            return false;
        }
        if from == to {
            return true;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        match self.selected {
            Some(selected) if selected == from => self.selected = Some(to),
            Some(selected) if from < selected && selected <= to => {
                self.selected = Some(selected - 1);
            }
            Some(selected) if to <= selected && selected < from => {
                self.selected = Some(selected + 1);
            }
            _ => {}
        }
        true
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.selected.and_then(|index| self.items.get(index))
    }

    pub fn current_mut(&mut self) -> Option<&mut QueueItem> {
        self.selected.and_then(|index| self.items.get_mut(index))
    }
}

/// Файлы папки, которых в очереди ещё нет, дописываются в конец. Очередь из
/// настроек — главный список, но она не должна прятать новые файлы: раньше
/// папка читалась только при пустой очереди, и положенный позже трек пропадал.
///
/// Сравнение путей вынесено наружу: в программе это `samePath` (Windows не
/// различает регистр), в тестах хватает равенства. Порядок уже добавленных
/// пунктов, выбранный индекс и внешние треки не меняются.
pub fn add_missing_local_files<I, S, M>(queue: &mut Queue, files: I, same: S, make: M) -> usize
where
    I: IntoIterator,
    I::Item: AsRef<str>,
    S: Fn(&str, &str) -> bool,
    M: Fn(&str) -> QueueItem,
{
    let mut added = 0;
    for path in files {
        let path = path.as_ref();
        let known = queue
            .items()
            .iter()
            .any(|item| item.is_local() && same(&item.id, path));
        if known {
            continue;
        }
        queue.add(make(path));
        added += 1;
    }
    added
}

/// Сериализует очередь в объект `queue` для `config.json`.
pub fn write_queue_json(queue: &Queue) -> Value {
    let items = queue
        .items()
        .iter()
        .map(|item| {
            let mut value = serde_json::Map::new();
            value.insert("source".to_owned(), text(item.source.name()));
            value.insert("id".to_owned(), text(&item.id));
            value.insert("title".to_owned(), text(&item.title));
            value.insert("artist".to_owned(), text(&item.artist));
            value.insert("durationMs".to_owned(), number(item.duration_ms));
            value.insert("preview".to_owned(), Value::Bool(item.preview));
            value.insert("state".to_owned(), text(item.state.name()));
            value.insert(
                "progress".to_owned(),
                number(i64::from(item.progress.clamp(0, 100))),
            );
            // Пустые необязательные поля не пишутся: файл читает человек.
            if !item.error.is_empty() {
                value.insert("error".to_owned(), text(&item.error));
            }
            if !item.source_url.is_empty() {
                value.insert("sourceUrl".to_owned(), text(&item.source_url));
            }
            if !item.path.is_empty() {
                value.insert("path".to_owned(), text(&item.path));
            }
            Value::Object(value)
        })
        .collect::<Vec<_>>();
    let selected = queue
        .selected()
        .map_or(-1, |index| i64::try_from(index).unwrap_or(-1));
    object([
        ("selected", number(selected)),
        ("items", Value::Array(items)),
    ])
}

/// Читает очередь из корня настроек. Битая и отсутствующая секция дают пустую
/// очередь; неизвестные источник и состояние становятся значениями по
/// умолчанию, пункт без id пропускается — он бесполезен.
pub fn read_queue_json(root: &Value) -> Queue {
    let mut queue = Queue::new();
    let Some(section) = section(root, "queue") else {
        return queue;
    };

    let selected = get_int(section, "selected", -1);
    if let Some(items) = section.get("items").and_then(Value::as_array) {
        for value in items {
            if !value.is_object() {
                continue;
            }
            let mut item = QueueItem::default();
            let source = get_string(value, "source");
            if !source.is_empty() {
                item.source = SourceKind::from_name(&source).unwrap_or(SourceKind::Unknown);
            }
            item.id = get_string(value, "id");
            if item.id.is_empty() {
                continue; // пункт без id бесполезен
            }
            item.title = get_string(value, "title");
            item.artist = get_string(value, "artist");
            item.duration_ms = get_int_clamped(value, "durationMs", 0, 0, 1_000_000);
            item.preview = get_bool(value, "preview", false);
            if let Some(state) = DownloadState::from_name(&get_string(value, "state")) {
                item.state = state;
            }
            item.progress = get_int_clamped(value, "progress", 0, 0, 100) as i32;
            item.error = get_string(value, "error");
            item.source_url = get_string(value, "sourceUrl");
            item.path = get_string(value, "path");
            queue.add(item);
        }
    }
    queue.select(usize::try_from(selected).ok());
    queue
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_link::SourceKind;
    use serde_json::json;

    #[test]
    fn tracks_items_selection_and_moves() {
        let mut queue = Queue::new();
        assert!(queue.is_empty());
        assert_eq!(queue.selected(), None);
        assert!(queue.current().is_none());

        queue.add(local_queue_item("a.mp3", "A", "Artist A"));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.selected(), Some(0));
        assert_eq!(queue.current().map(|item| item.title.as_str()), Some("A"));
        assert_eq!(
            queue.current().map(|item| item.state),
            Some(DownloadState::Ready)
        );

        let mut track = SourceTrack {
            kind: SourceKind::Deezer,
            id: "3135556".to_owned(),
            title: "B".to_owned(),
            artist: "Artist B".to_owned(),
            duration_ms: 180_000,
            preview: true,
            ..SourceTrack::default()
        };
        queue.add(track_queue_item(&track));
        assert_eq!(queue.len(), 2);
        assert!(queue.items()[1].is_external());
        assert_eq!(queue.items()[1].state, DownloadState::Preview);
        assert!(queue.items()[1].preview);

        track.kind = SourceKind::Spotify;
        track.preview = false;
        queue.add(track_queue_item(&track));
        assert_eq!(queue.items()[2].state, DownloadState::MetadataOnly);

        queue.select(Some(1));
        assert_eq!(queue.selected(), Some(1));
        assert_eq!(
            queue.current().map(|item| item.id.as_str()),
            Some("3135556")
        );
        queue.select(Some(99));
        assert_eq!(queue.selected(), None);
        queue.select(Some(1));

        assert!(queue.move_item(0, 2));
        assert_eq!(queue.items()[2].id, "a.mp3");
        assert_eq!(queue.selected(), Some(0)); // курсор сдвинулся вместе с пунктом

        assert!(queue.remove(0));
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.selected(), Some(0));
        assert!(!queue.remove(99));
        queue.clear();
        assert!(queue.is_empty());
        assert_eq!(queue.selected(), None);

        assert!(!queue.move_item(0, 0));
    }

    #[test]
    fn moves_keep_cursor_on_the_same_item() {
        let mut queue = Queue::new();
        for name in ["a", "b", "c", "d"] {
            queue.add(local_queue_item(name, name, ""));
        }

        queue.select(Some(2)); // "c"
        assert!(queue.move_item(2, 0));
        assert_eq!(queue.selected(), Some(0));
        assert_eq!(queue.current().map(|item| item.id.as_str()), Some("c"));

        queue.select(Some(1)); // "a"
        assert!(queue.move_item(1, 3));
        assert_eq!(queue.selected(), Some(3));
        assert_eq!(queue.current().map(|item| item.id.as_str()), Some("a"));

        assert!(!queue.move_item(9, 0));
        assert!(!queue.move_item(0, 9));
    }

    #[test]
    fn merges_new_folder_files_into_saved_queue() {
        let mut queue = Queue::new();
        queue.add(local_queue_item("C:\\Music\\a.mp3", "A", "Artist A"));
        let external = SourceTrack {
            kind: SourceKind::Deezer,
            id: "123".to_owned(),
            title: "Remote".to_owned(),
            ..SourceTrack::default()
        };
        queue.add(track_queue_item(&external));
        queue.select(Some(1));

        let same = |left: &str, right: &str| left == right;
        let make = |path: &str| local_queue_item(path, path, "");

        // Старый файл, новый файл и снова старый: добавляется только новый.
        let added = add_missing_local_files(
            &mut queue,
            ["C:\\Music\\a.mp3", "C:\\Music\\b.mp3", "C:\\Music\\a.mp3"],
            same,
            make,
        );
        assert_eq!(added, 1);
        assert_eq!(queue.len(), 3);
        assert_eq!(queue.items()[0].id, "C:\\Music\\a.mp3");
        assert_eq!(queue.items()[1].id, "123");
        assert_eq!(queue.items()[2].id, "C:\\Music\\b.mp3");
        assert_eq!(queue.selected(), Some(1)); // выбор пользователя не сдвинулся

        // Повторный запуск ничего не дублирует.
        assert_eq!(
            add_missing_local_files(
                &mut queue,
                ["C:\\Music\\a.mp3", "C:\\Music\\b.mp3"],
                same,
                make
            ),
            0
        );
        assert_eq!(queue.len(), 3);

        // Внешний трек с тем же id, что и путь, не считается локальным файлом.
        let mut other = Queue::new();
        other.add(track_queue_item(&external));
        assert_eq!(add_missing_local_files(&mut other, ["123"], same, make), 1);
    }

    #[test]
    fn badges_and_download_status_text() {
        assert_eq!(queue_badge(SourceKind::Local), "[файл]");
        assert_eq!(queue_badge(SourceKind::Deezer), "[DZ]");
        assert_eq!(queue_badge(SourceKind::Deezer), "[DZ]");
        assert_eq!(queue_badge(SourceKind::Spotify), "[SP]");
        assert_eq!(queue_badge(SourceKind::Unknown), "[?]");

        let mut item = QueueItem {
            source: SourceKind::Deezer,
            state: DownloadState::Queued,
            ..QueueItem::default()
        };
        assert_eq!(item.status_text(), "queued");
        item.state = DownloadState::Downloading;
        item.progress = 143;
        assert_eq!(item.status_text(), "downloading 100%");
        item.progress = 43;
        assert_eq!(item.status_text(), "downloading 43%");
        item.state = DownloadState::Preview;
        assert_eq!(item.status_text(), "preview 30 s");
        item.state = DownloadState::MetadataOnly;
        assert_eq!(item.status_text(), "metadata only");
        item.state = DownloadState::Error;
        item.error = "line one\nline two".to_owned();
        assert_eq!(item.status_text(), "error: line one line two");
        item.state = DownloadState::Unavailable;
        assert_eq!(item.status_text(), "unavailable");

        // У локального файла нет отдельной строки состояния: он уже на диске.
        let mut local = local_queue_item("a.mp3", "A", "B");
        assert!(local.status_text().is_empty());
        local.state = DownloadState::Downloading;
        local.progress = 10;
        assert_eq!(local.status_text(), "downloading 10%");
        assert!(local.playable());
    }

    #[test]
    fn short_error_text_is_single_line_and_limited() {
        let text = "x".repeat(60);
        let short = short_text(&text, SHORT_TEXT_LIMIT);
        assert_eq!(short.chars().count(), SHORT_TEXT_LIMIT + 3);
        assert!(short.ends_with("..."));

        // Ровно в лимит — без многоточия.
        assert_eq!(short_text(&"y".repeat(48), 48), "y".repeat(48));
        // Кириллица не рвётся посередине буквы: считаем символы, а не байты.
        let cyrillic = "ошибка ".repeat(10);
        let short = short_text(&cyrillic, 10);
        assert!(short.starts_with("ошибка"));
        assert_eq!(short.chars().count(), 13); // 10 знаков и многоточие
    }

    #[test]
    fn json_roundtrip_keeps_state() {
        let mut source = Queue::new();
        source.add(local_queue_item("C:\\m\\a.mp3", "A", "Artist A"));

        let track = SourceTrack {
            kind: SourceKind::Deezer,
            id: "https://deezer.com/a/b".to_owned(),
            title: "B".to_owned(),
            artist: "Artist B".to_owned(),
            duration_ms: 240_000,
            source_url: "https://deezer.com/a/b".to_owned(),
            ..SourceTrack::default()
        };
        let mut downloading = track_queue_item(&track);
        downloading.state = DownloadState::Downloading;
        downloading.progress = 43;
        downloading.path = "C:\\cache\\deezer\\track-1a2b3c4d.mp3".to_owned();
        source.add(downloading);
        source.select(Some(1));

        let written = json!({ "queue": write_queue_json(&source) });
        let text = serde_json::to_string(&written).expect("JSON собирается");
        assert!(text.contains("\"selected\":1"));
        assert!(text.contains("\"progress\":43"));
        assert!(text.contains("\"source\":\"deezer\""));

        let parsed: Value = serde_json::from_str(&text).expect("JSON разбирается");
        let restored = read_queue_json(&parsed);
        assert_eq!(restored.len(), 2);
        assert_eq!(restored.selected(), Some(1));
        assert_eq!(restored.items()[0].id, "C:\\m\\a.mp3");
        assert_eq!(restored.items()[0].state, DownloadState::Ready);
        assert_eq!(restored.items()[1].title, "B");
        assert_eq!(restored.items()[1].state, DownloadState::Downloading);
        assert_eq!(restored.items()[1].progress, 43);
        assert_eq!(restored.items()[1].source_url, "https://deezer.com/a/b");
        assert_eq!(
            restored.items()[1].path,
            "C:\\cache\\deezer\\track-1a2b3c4d.mp3"
        );
        assert!(restored.items()[1].playable());
        assert!(restored.items()[0].playable());
        assert!(!track_queue_item(&track).playable());

        // Битые значения не роняют разбор: неизвестные источник/состояние
        // превращаются в значения по умолчанию, пункт без id пропускается.
        let dirty = json!({
            "queue": {
                "selected": 7,
                "items": [
                    { "source": "nope", "state": "nope", "durationMs": -5, "progress": 900 },
                    { "id": "ok.mp3" }
                ]
            }
        });
        let dirty_queue = read_queue_json(&dirty);
        assert_eq!(dirty_queue.len(), 1);
        assert_eq!(dirty_queue.items()[0].id, "ok.mp3");
        assert_eq!(dirty_queue.items()[0].source, SourceKind::Local);
        assert_eq!(dirty_queue.selected(), None); // 7 вне диапазона — курсор снят
        assert!(read_queue_json(&json!({})).is_empty());
    }
}
