//! Пункты очереди глазами `main`: ключи, названия, поиск и ссылки на сервис.
//! Чистые функции без файлов и сети — порт помощников из начала `main.cpp`.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use slmm_core::{
    DownloadState, QueueItem, SourceKind, SourceTrack, format_clock, queue_badge,
    track_info_from_path, track_queue_item,
};
use slmm_ui::screen::SearchHit;

use crate::files::same_path;

/// Ключ пункта: источник и id. По нему ищется дубль, пункт загрузки и сдвиг
/// текста внешнего трека. Индекс для этого не годится: очередь переставляют.
pub fn item_key(item: &QueueItem) -> String {
    format!("{}:{}", item.source.name(), item.id)
}

/// Название для экрана и LRCLIB: из очереди, иначе из имени файла, иначе id.
pub fn item_title(item: &QueueItem) -> String {
    if !item.title.is_empty() {
        return item.title.clone();
    }
    if item.is_local() {
        return track_info_from_path(&item.id).title;
    }
    item.id.clone()
}

pub fn item_artist(item: &QueueItem) -> String {
    if !item.artist.is_empty() {
        return item.artist.clone();
    }
    if item.is_local() {
        track_info_from_path(&item.id).artist
    } else {
        String::new()
    }
}

pub fn item_as_track(item: &QueueItem) -> SourceTrack {
    SourceTrack {
        kind: item.source,
        id: item.id.clone(),
        title: item_title(item),
        artist: item_artist(item),
        duration_ms: item.duration_ms,
        preview: item.preview,
        source_url: item.source_url.clone(),
        ..SourceTrack::default()
    }
}

/// Пункт из найденного трека. Локальный файл сразу готов к игре.
pub fn queue_item_from_track(track: &SourceTrack) -> QueueItem {
    let mut item = track_queue_item(track);
    if track.kind == SourceKind::Local {
        item.state = DownloadState::Ready;
    }
    item
}

/// Уже есть в очереди: тот же источник и id (у файла — тот же путь).
pub fn same_item(left: &QueueItem, right: &QueueItem) -> bool {
    left.source == right.source
        && if left.is_local() {
            same_path(&left.id, &right.id)
        } else {
            left.id == right.id
        }
}

/// Сдвиг текста хранится по пути трека. Уже сохранённый ключ
/// переиспользуется даже при другом регистре: иначе у трека было бы две записи.
pub fn lyrics_offset_key(offsets: &BTreeMap<String, i64>, track: &str) -> String {
    if offsets.contains_key(track) {
        return track.to_owned();
    }
    offsets
        .keys()
        .find(|key| same_path(key, track))
        .cloned()
        .unwrap_or_else(|| track.to_owned())
}

/// Подстрока без учёта регистра ASCII. Кириллица сравнивается как есть, как в
/// C++: лишняя таблица Unicode тут не нужна.
pub fn contains_fold(text: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let text = text.as_bytes();
    let query = query.as_bytes();
    text.windows(query.len())
        .any(|window| window.eq_ignore_ascii_case(query))
}

/// Результат поиска: плашка источника и длительность или пометка превью.
pub fn make_hit(track: SourceTrack) -> SearchHit {
    let status = if track.preview {
        "30 s preview".to_owned()
    } else if track.duration_ms > 0 {
        format_clock(track.duration_ms)
    } else {
        String::new()
    };
    SearchHit {
        badge: queue_badge(track.kind).to_owned(),
        status,
        track,
    }
}

/// Страница трека в сервисе. Пусто — ссылки нет.
pub fn service_url(item: &QueueItem) -> String {
    if !item.source_url.is_empty() {
        return item.source_url.clone();
    }
    match item.source {
        SourceKind::Deezer => format!("https://www.deezer.com/track/{}", item.id),
        SourceKind::Spotify => format!("spotify:track:{}", item.id),
        SourceKind::Local | SourceKind::Unknown => String::new(),
    }
}

/// Открыть ссылку в браузере или в официальном клиенте (`spotify:...`). Вместо
/// `ShellExecuteW` — системный обработчик ссылок: `unsafe` в `slmm-app` запрещён.
pub fn open_in_shell(url: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("empty link".to_owned());
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    let mut child = command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The system cannot open the link".to_owned())?;
    // Ждём в стороне: кадр не стоит, а завершённый процесс не висит зомби.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slmm_core::local_queue_item;

    fn external(kind: SourceKind, id: &str) -> QueueItem {
        QueueItem {
            source: kind,
            id: id.to_owned(),
            ..QueueItem::default()
        }
    }

    #[test]
    fn keys_join_source_and_id() {
        assert_eq!(item_key(&external(SourceKind::Deezer, "42")), "deezer:42");
    }

    #[test]
    fn titles_fall_back_to_file_name_then_id() {
        let local = local_queue_item("music/first light (demo artist).mp3", "", "");
        assert_eq!(item_title(&local), "first light");
        assert_eq!(item_artist(&local), "demo artist");
        let remote = external(SourceKind::Deezer, "https://deezer.com/a/b");
        assert_eq!(item_title(&remote), "https://deezer.com/a/b");
        assert_eq!(item_artist(&remote), "");
    }

    #[test]
    fn local_tracks_are_ready_external_are_queued() {
        let local = queue_item_from_track(&SourceTrack {
            kind: SourceKind::Local,
            id: "a.mp3".to_owned(),
            ..SourceTrack::default()
        });
        assert_eq!(local.state, DownloadState::Ready);
        let remote = queue_item_from_track(&SourceTrack {
            kind: SourceKind::Deezer,
            id: "1".to_owned(),
            ..SourceTrack::default()
        });
        assert_eq!(remote.state, DownloadState::Queued);
    }

    #[test]
    fn offset_key_reuses_stored_spelling() {
        let mut offsets = BTreeMap::new();
        offsets.insert("a.mp3".to_owned(), 300);
        assert_eq!(lyrics_offset_key(&offsets, "a.mp3"), "a.mp3");
        assert_eq!(lyrics_offset_key(&offsets, "b.mp3"), "b.mp3");
        if cfg!(windows) {
            assert_eq!(lyrics_offset_key(&offsets, "A.MP3"), "a.mp3");
        }
    }

    #[test]
    fn fold_search_ignores_ascii_case_only() {
        assert!(contains_fold("Daft Punk", "punk"));
        assert!(contains_fold("anything", ""));
        assert!(!contains_fold("ab", "abc"));
        assert!(contains_fold("Кино", "Кино"));
        assert!(!contains_fold("Кино", "кино"));
    }

    #[test]
    fn hits_show_preview_or_length() {
        let preview = make_hit(SourceTrack {
            kind: SourceKind::Deezer,
            preview: true,
            ..SourceTrack::default()
        });
        assert_eq!(preview.badge, "[DZ]");
        assert_eq!(preview.status, "30 s preview");
        let full = make_hit(SourceTrack {
            duration_ms: 61_000,
            ..SourceTrack::default()
        });
        assert_eq!(full.status, format_clock(61_000));
    }

    #[test]
    fn service_links() {
        assert_eq!(
            service_url(&external(SourceKind::Deezer, "3135556")),
            "https://www.deezer.com/track/3135556"
        );
        assert_eq!(
            service_url(&external(SourceKind::Spotify, "abc")),
            "spotify:track:abc"
        );
        assert_eq!(service_url(&local_queue_item("a.mp3", "", "")), "");
        assert!(open_in_shell("").is_err());
    }

    #[test]
    fn duplicates_compare_source_and_id() {
        let a = external(SourceKind::Deezer, "1");
        assert!(same_item(&a, &external(SourceKind::Deezer, "1")));
        assert!(!same_item(&a, &external(SourceKind::Spotify, "1")));
    }
}
