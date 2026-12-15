//! Кэш скачанных треков: имя файла по источнику и id, расширение по типу
//! содержимого, вытеснение самых старых файлов по лимиту размера. Здесь только
//! чистые расчёты: папки читает вызывающий код, поэтому политику можно
//! проверить без диска и без сети.
//!
//! Порт `src/core/cache.h`.

use std::path::{Path, PathBuf};

use crate::source_link::SourceKind;

/// Подпапка кэша на источник: `<кэш>/audio/<источник>/<файл>`.
pub fn cache_source_folder(kind: SourceKind) -> &'static str {
    kind.name()
}

/// Хэш FNV-1a: нужен, чтобы разные id с одинаковым началом не попали в один
/// файл после обрезки длинного имени.
pub fn cache_hash(text: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for byte in text.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/// id в безопасный для имени файла вид: буквы, цифры, «-», «_» и «.»; всё
/// остальное (включая «/» у ссылки) заменяется подчёркиванием.
pub fn cache_safe_name(id: &str, limit: usize) -> String {
    let mut out = String::with_capacity(id.len().min(limit));
    for byte in id.bytes().take(limit) {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
        out.push(char::from(if plain { byte } else { b'_' }));
    }
    out.trim_start_matches('.').to_owned()
}

/// Расширение из адреса потока: подпись CDN оканчивается на `.mp3`/`.m4a`, но
/// может и не оканчиваться ничем — тогда берётся mp3.
pub fn cache_extension_from_url(url: &str) -> String {
    let url = match url.find(['?', '#']) {
        Some(cut) => &url[..cut],
        None => url,
    };
    let dot = url.rfind('.');
    let slash = url.rfind('/');
    let Some(dot) = dot else {
        return ".mp3".to_owned();
    };
    if slash.is_some_and(|slash| dot < slash) {
        return ".mp3".to_owned();
    }
    let extension = cache_safe_name(&url[dot + 1..], 6).to_ascii_lowercase();
    if extension.len() < 2 {
        ".mp3".to_owned()
    } else {
        format!(".{extension}")
    }
}

/// Расширение по `Content-Type` или MIME перекодирования. Неизвестный тип —
/// пустая строка: вызывающий возьмёт расширение из URL.
pub fn cache_extension_from_content_type(content_type: &str) -> String {
    if content_type.starts_with("audio/mpeg") || content_type.starts_with("audio/mp3") {
        return ".mp3".to_owned();
    }
    if content_type.starts_with("audio/mp4")
        || content_type.starts_with("audio/aac")
        || content_type.starts_with("audio/x-m4a")
    {
        return ".m4a".to_owned();
    }
    if content_type.starts_with("audio/ogg") || content_type.starts_with("audio/opus") {
        return ".ogg".to_owned();
    }
    if content_type.starts_with("audio/wav") || content_type.starts_with("audio/x-wav") {
        return ".wav".to_owned();
    }
    String::new()
}

/// Имя файла в кэше: `<id>-<hash>.<ext>`. Читаемое начало помогает глазами
/// находить трек в папке, хэш снимает совпадения после обрезки.
pub fn cache_file_name(id: &str, extension: &str) -> String {
    let mut name = cache_safe_name(id, 48);
    if name.is_empty() {
        name.push_str("track");
    }
    let hash = cache_hash(id);
    format!("{name}-{hash:08x}{}", cache_suffix(extension))
}

/// Расширение в виде `.mp3`. Точка возвращается вручную: [`cache_safe_name`]
/// снимает ведущие точки (они нужны для id, но не для расширения).
fn cache_suffix(extension: &str) -> String {
    let extension = extension.strip_prefix('.').unwrap_or(extension);
    let cleaned = cache_safe_name(extension, 8).to_ascii_lowercase();
    if cleaned.len() < 2 {
        ".mp3".to_owned()
    } else {
        format!(".{cleaned}")
    }
}

/// Один файл кэша на диске: размер и время изменения для вытеснения по
/// давности.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheEntry {
    pub path: PathBuf,
    pub size: u64,
    /// 0 — время неизвестно, такой файл вытесняется первым.
    pub modified_ms: i64,
}

/// Суммарный размер кэша.
pub fn cache_total_bytes(entries: &[CacheEntry]) -> u64 {
    entries
        .iter()
        .fold(0u64, |total, entry| total.saturating_add(entry.size))
}

/// Что удалить, чтобы кэш влез в лимит. `limit_bytes == 0` — без лимита.
/// `keep` — только что скачанный файл: его не трогаем никогда, иначе загрузка
/// тут же стёрла бы свой результат. Самые старые файлы уходят первыми.
pub fn plan_cache_eviction(
    entries: &[CacheEntry],
    limit_bytes: u64,
    keep: Option<&Path>,
) -> Vec<PathBuf> {
    let mut victims = Vec::new();
    if limit_bytes == 0 {
        return victims;
    }

    let mut entries = entries.to_vec();
    entries.sort_by(|left, right| {
        left.modified_ms
            .cmp(&right.modified_ms)
            .then_with(|| left.path.cmp(&right.path))
    });

    let mut total = cache_total_bytes(&entries);
    for entry in &entries {
        if total <= limit_bytes {
            break;
        }
        if keep.is_some_and(|keep| keep == entry.path) {
            continue;
        }
        victims.push(entry.path.clone());
        total = total.saturating_sub(entry.size);
    }
    victims
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_is_stable_and_safe() {
        // Один и тот же трек всегда попадает в один файл: иначе повторная
        // загрузка плодила бы копии в кэше.
        let name = cache_file_name("123456789", ".mp3");
        assert_eq!(name, cache_file_name("123456789", ".mp3"));
        assert!(name.starts_with("123456789-"));
        assert!(name.len() > 10);
        assert!(name.ends_with(".mp3"));

        // Ссылка в роли id не превращается в путь: разделители заменяются.
        let from_url = cache_file_name("https://deezer.com/a/b", ".mp3");
        assert!(!from_url.contains('/'));
        assert!(!from_url.contains('\\'));
        assert!(from_url.starts_with("https___deezer.com_a_b-"));

        // Длинные id обрезаются, но хэш разводит совпавшие начала.
        let long_a = cache_file_name(&format!("{}first", "a".repeat(120)), ".mp3");
        let long_b = cache_file_name(&format!("{}second", "a".repeat(120)), ".mp3");
        assert_ne!(long_a, long_b);
        assert!(long_a.len() < 80);

        assert_eq!(cache_safe_name("..hidden", 48), "hidden");
        assert_eq!(cache_safe_name("", 48), "");
        assert!(cache_file_name("", ".mp3").starts_with("track-"));
        assert_eq!(cache_source_folder(SourceKind::Deezer), "deezer");
        assert_eq!(cache_source_folder(SourceKind::Unknown), "unknown");
    }

    #[test]
    fn extension_comes_from_url_or_type() {
        assert_eq!(
            cache_extension_from_url("https://cdn.test/media/file.mp3?sig=abc"),
            ".mp3"
        );
        assert_eq!(
            cache_extension_from_url("https://cdn.test/media/file.M4A"),
            ".m4a"
        );
        assert_eq!(cache_extension_from_url("https://cdn.test/stream"), ".mp3");
        assert_eq!(
            cache_extension_from_url("https://cdn.test/a.b/stream"),
            ".mp3"
        );
        assert_eq!(cache_extension_from_url(""), ".mp3");

        assert_eq!(cache_extension_from_content_type("audio/mpeg"), ".mp3");
        assert_eq!(cache_extension_from_content_type("audio/mp4"), ".m4a");
        assert_eq!(cache_extension_from_content_type("audio/aac"), ".m4a");
        assert_eq!(
            cache_extension_from_content_type("audio/ogg; codecs=opus"),
            ".ogg"
        );
        assert_eq!(cache_extension_from_content_type("audio/wav"), ".wav");
        // Неизвестный тип — пустая строка.
        assert_eq!(cache_extension_from_content_type("application/json"), "");
        assert_eq!(cache_extension_from_content_type(""), "");

        // Расширение без точки приводится к нормальному виду и не ломает имя.
        let dotless = cache_file_name("id", "mp3");
        assert!(dotless.starts_with("id-"));
        assert!(dotless.ends_with(".mp3"));
        // Известное расширение сохраняется, а не подменяется на mp3.
        assert!(cache_file_name("id", ".m4a").ends_with(".m4a"));
        assert!(cache_file_name("id", "OGG").ends_with(".ogg"));
    }

    #[test]
    fn eviction_drops_oldest_first() {
        let keep = Path::new("c:/cache/deezer/new.mp3");

        let oldest = CacheEntry {
            path: PathBuf::from("c:/cache/deezer/old.mp3"),
            size: 40_000,
            modified_ms: 1_000,
        };
        let middle = CacheEntry {
            path: PathBuf::from("c:/cache/deezer/mid.mp3"),
            size: 40_000,
            modified_ms: 2_000,
        };
        let newest = CacheEntry {
            path: PathBuf::from("c:/cache/deezer/new.mp3"),
            size: 40_000,
            modified_ms: 3_000,
        };

        // Без лимита ничего не удаляется, даже если файлов много.
        assert!(
            plan_cache_eviction(&[oldest.clone(), middle.clone(), newest.clone()], 0, None)
                .is_empty()
        );
        // Всё влезает — удалять нечего.
        assert!(
            plan_cache_eviction(
                &[oldest.clone(), middle.clone(), newest.clone()],
                200_000,
                None
            )
            .is_empty()
        );

        let victims = plan_cache_eviction(
            &[newest.clone(), oldest.clone(), middle.clone()],
            80_000,
            None,
        );
        assert_eq!(victims.len(), 1);
        assert_eq!(victims[0], oldest.path);

        // Только что скачанный файл не вытесняется, даже если он самый старый.
        let victims = plan_cache_eviction(
            &[oldest.clone(), middle.clone(), newest.clone()],
            80_000,
            Some(oldest.path.as_path()),
        );
        assert_eq!(victims.len(), 1);
        assert_eq!(victims[0], middle.path);

        // Файл без времени изменения уходит первым.
        let unknown = CacheEntry {
            path: PathBuf::from("c:/cache/deezer/unknown.mp3"),
            size: 40_000,
            modified_ms: 0,
        };
        let victims = plan_cache_eviction(&[middle.clone(), unknown.clone()], 40_000, None);
        assert_eq!(victims.len(), 1);
        assert_eq!(victims[0], unknown.path);

        // Лимит меньше одного файла: уходят все, кроме защищённого.
        let victims = plan_cache_eviction(
            &[oldest.clone(), middle.clone(), newest.clone()],
            1,
            Some(keep),
        );
        assert_eq!(victims.len(), 2);
        assert_eq!(cache_total_bytes(&[oldest, middle, newest]), 120_000);
    }
}
