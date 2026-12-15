//! Кэш текстов LRCLIB и правило «один запрос на трек за сеанс».
//!
//! `slmm_sources::LrcLib` только спрашивает сервис и разбирает ответ; файлы —
//! забота приложения. Порт `lrcLibCacheKey`, `lrcLibCacheFileName`,
//! `lrcLibSidecarPath` и `LrcLibSource::ensureLyrics`. Имена файлов кэша совпадают
//! с C++-версией байт в байт: уже скачанные тексты не теряются.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use slmm_core::{SourceTrack, write_lyrics};
use slmm_net::HttpClient;
use slmm_sources::{LrcLib, LyricsQuery, SourceError};

use crate::files::{read_text, write_file_atomic};

/// Свёртка имени: нижний регистр ASCII, пунктуация → один пробел. Байты вне
/// ASCII остаются как есть.
pub fn fold_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for symbol in text.chars() {
        if symbol.is_ascii() && !symbol.is_ascii_alphanumeric() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(symbol.to_ascii_lowercase());
    }
    out
}

/// Ключ трека: исполнитель, название и секунды через `\x1f`.
pub fn cache_key(track: &SourceTrack) -> String {
    let seconds = if track.duration_ms > 0 {
        track.duration_ms / 1000
    } else {
        0
    };
    format!(
        "{}\u{1f}{}\u{1f}{seconds}",
        fold_name(&track.artist),
        fold_name(&track.title)
    )
}

/// Имя файла кэша: читаемое начало и FNV-1a от ключа, чтобы одноимённые
/// треки разных исполнителей не затирали друг друга.
pub fn cache_file_name(track: &SourceTrack) -> String {
    let mut base = track.artist.clone();
    if !base.is_empty() && !track.title.is_empty() {
        base.push_str(" - ");
    }
    base.push_str(&track.title);
    if track.duration_ms > 0 {
        base.push_str(&format!(" ({}s)", track.duration_ms / 1000));
    }

    let mut safe = String::new();
    let mut pending_dash = false;
    for byte in base.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            if pending_dash && !safe.is_empty() {
                safe.push('-');
            }
            pending_dash = false;
            safe.push(char::from(byte));
        } else {
            pending_dash = true;
        }
        if safe.len() >= 80 {
            break;
        }
    }
    if safe.is_empty() {
        safe.push_str("track");
    }

    let mut hash: u32 = 2_166_136_261;
    for byte in cache_key(track).bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    format!("{safe}-{hash:08x}.lrc")
}

/// LRC рядом с аудио: `<имя трека>.lrc`.
pub fn sidecar_path(audio: &Path) -> PathBuf {
    audio.with_extension("lrc")
}

/// Тексты на диске плюс память о уже заданных вопросах. Живёт в потоке
/// воркера.
#[derive(Debug)]
pub struct LyricsStore {
    cache_dir: PathBuf,
    requested: HashSet<String>,
}

impl LyricsStore {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            requested: HashSet::new(),
        }
    }

    pub fn cached_path(&self, track: &SourceTrack) -> PathBuf {
        self.cache_dir.join(cache_file_name(track))
    }

    /// Повтор по явной команде (клавиша Y): сервис можно спросить снова.
    pub fn forget_requests(&mut self) {
        self.requested.clear();
    }

    /// Готовый текст без сети: LRC рядом с аудио, затем кэш (он же
    /// копируется к аудио, если можно). `None` — на диске ничего.
    pub fn find_local(&self, track: &SourceTrack, audio: Option<&Path>) -> Option<PathBuf> {
        let sidecar = audio.map(sidecar_path);
        if let Some(sidecar) = &sidecar {
            if read_text(sidecar).is_some_and(|text| !text.is_empty()) {
                return Some(sidecar.clone());
            }
        }
        let cached = self.cached_path(track);
        let text = read_text(&cached).filter(|text| !text.is_empty())?;
        if let Some(sidecar) = sidecar {
            if write_file_atomic(&sidecar, &text).is_ok() {
                return Some(sidecar);
            }
        }
        Some(cached)
    }

    /// Порт `ensureLyrics`: диск, потом сеть. Текст из сети ложится в кэш и рядом
    /// с аудио. Ошибка — текст для строки состояния.
    pub fn ensure(
        &mut self,
        lrclib: &LrcLib,
        client: &mut HttpClient<'_>,
        track: &SourceTrack,
        audio: Option<&Path>,
    ) -> Result<PathBuf, String> {
        if let Some(found) = self.find_local(track, audio) {
            return Ok(found);
        }
        // Один запрос на трек за сеанс: повторные вызовы не долбят сервер,
        // даже если текста нет.
        if !self.requested.insert(cache_key(track)) {
            return Err("No lyrics found".to_owned());
        }
        let query = LyricsQuery {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: String::new(),
            duration_ms: track.duration_ms,
        };
        let found = lrclib.fetch(client, &query).map_err(|error| match error {
            // 429 — тихий отказ, как в C++: лимит не повод пугать ошибкой.
            SourceError::LyricsNotFound | SourceError::RateLimited { .. } => {
                "No lyrics found".to_owned()
            }
            other => other.to_string(),
        })?;
        let text = write_lyrics(&found.lyrics);
        if text.trim().is_empty() {
            return Err("No lyrics found".to_owned());
        }

        let cached = self.cached_path(track);
        let cached_ok = fs::create_dir_all(&self.cache_dir).is_ok()
            && write_file_atomic(&cached, &text).is_ok();
        if let Some(sidecar) = audio.map(sidecar_path) {
            if write_file_atomic(&sidecar, &text).is_ok() {
                return Ok(sidecar);
            }
        }
        if cached_ok {
            Ok(cached)
        } else {
            Err("Lyrics found but could not be saved".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(artist: &str, title: &str, duration_ms: i64) -> SourceTrack {
        SourceTrack {
            artist: artist.to_owned(),
            title: title.to_owned(),
            duration_ms,
            ..SourceTrack::default()
        }
    }

    #[test]
    fn fold_drops_punctuation_and_case() {
        assert_eq!(
            fold_name("  AC/DC -- Back in Black! "),
            "ac dc back in black"
        );
        assert_eq!(fold_name("Кино"), "Кино");
    }

    #[test]
    fn key_uses_whole_seconds() {
        assert_eq!(cache_key(&track("A", "B", 215_900)), "a\u{1f}b\u{1f}215");
        assert_eq!(cache_key(&track("A", "B", 0)), "a\u{1f}b\u{1f}0");
    }

    #[test]
    fn file_name_matches_the_cpp_version() {
        // Значения посчитаны по алгоритму `lrcLibCacheFileName`: старый кэш читается.
        assert_eq!(
            cache_file_name(&track("Daft Punk", "One More Time", 320_000)),
            "Daft-Punk---One-More-Time-320s-9848137d.lrc"
        );
        assert_eq!(cache_file_name(&track("", "Кино", 0)), "track-67b9b706.lrc");
    }

    #[test]
    fn same_title_other_artist_gets_another_file() {
        assert_ne!(
            cache_file_name(&track("A", "Song", 0)),
            cache_file_name(&track("B", "Song", 0))
        );
    }

    #[test]
    fn sidecar_wins_over_cache() {
        let dir = std::env::temp_dir().join(format!("slmr-lyrics-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = LyricsStore::new(dir.join("cache"));
        let song = track("A", "B", 0);
        let audio = dir.join("song.mp3");
        assert_eq!(store.find_local(&song, Some(&audio)), None);

        // Текст из кэша копируется к аудио.
        write_file_atomic(&store.cached_path(&song), "[00:01]x\n").unwrap();
        assert_eq!(
            store.find_local(&song, Some(&audio)),
            Some(dir.join("song.lrc"))
        );
        assert_eq!(
            read_text(&dir.join("song.lrc")).as_deref(),
            Some("[00:01]x\n")
        );
        // У внешнего трека файла нет: текст остаётся в кэше.
        assert_eq!(
            store.find_local(&song, None),
            Some(store.cached_path(&song))
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
