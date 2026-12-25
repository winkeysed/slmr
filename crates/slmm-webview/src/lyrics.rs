//! Тексты песен: разбор LRC/plain-text, LRCLIB, активная строка и сдвиги.
//! Фронтенд получает уже разобранный документ и индекс активной строки.

use serde::{Deserialize, Serialize};
use slmm_core::{LyricLine, parse_lyrics, write_lyrics};
use slmm_net::{HttpClient, HttpSettings, ReqwestTransport};
use slmm_sources::{LrcLib, LyricsQuery, SourceError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLineData {
    /// Миллисекунды для синхронного LRC; `None` для обычного текста.
    pub time: Option<i64>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricsDocument {
    pub lines: Vec<LyricLineData>,
    pub synced: bool,
    pub raw: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsSnapshot {
    pub lines: Vec<LyricLineData>,
    pub synced: bool,
    pub source: String,
    pub offset_ms: i64,
    pub active_line: Option<usize>,
}

impl LyricsDocument {
    pub fn snapshot(&self, offset_ms: i64, position_ms: i64) -> LyricsSnapshot {
        LyricsSnapshot {
            lines: self.lines.clone(),
            synced: self.synced,
            source: self.source.clone(),
            offset_ms,
            active_line: active_line(self, position_ms, offset_ms),
        }
    }
}

/// Повторяет ключ сдвига из прежнего фронтенда: путь с `/`, без расширения,
/// в нижнем регистре.
pub fn path_stem(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let normalized = replaced.strip_prefix("./").unwrap_or(&replaced).to_lowercase();
    let dot = normalized.rfind('.');
    let slash = normalized.rfind('/');
    match dot {
        Some(dot) if dot > slash.map_or(0, |slash| slash + 1) => normalized[..dot].to_owned(),
        _ => normalized,
    }
}

pub fn parse_lyrics_document(source: &str, source_name: &str) -> LyricsDocument {
    let parsed = parse_lyrics(source);
    if !parsed.lines.is_empty() {
        return LyricsDocument {
            lines: parsed
                .lines
                .into_iter()
                .map(|line| LyricLineData {
                    time: Some(line.time),
                    text: line.text,
                })
                .collect(),
            synced: true,
            raw: source.to_owned(),
            source: source_name.to_owned(),
        };
    }

    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let lines = text
        .split('\n')
        .map(|line| LyricLineData {
            time: None,
            text: line.strip_suffix('\r').unwrap_or(line).to_owned(),
        })
        .collect();
    LyricsDocument {
        lines,
        synced: false,
        raw: source.to_owned(),
        source: source_name.to_owned(),
    }
}

/// Активная строка для синхронного текста. До первой метки активна первая
/// строка — так же, как в `slmm-core` и прежнем `activeLyricIndex`.
pub fn active_line(document: &LyricsDocument, position_ms: i64, offset_ms: i64) -> Option<usize> {
    if !document.synced || document.lines.is_empty() {
        return None;
    }
    let timed: Vec<LyricLine> = document
        .lines
        .iter()
        .filter_map(|line| {
            line.time.map(|time| LyricLine {
                time,
                text: line.text.clone(),
            })
        })
        .collect();
    slmm_core::active_lyric_index(&timed, position_ms, offset_ms)
}

pub fn lyric_seek_ms(
    document: &LyricsDocument,
    index: usize,
    offset_ms: i64,
) -> Option<u64> {
    let line = document.lines.get(index)?;
    if !document.synced {
        return None;
    }
    let time = line.time?;
    Some(slmm_core::effective_lyric_time(
        &LyricLine {
            time,
            text: line.text.clone(),
        },
        offset_ms,
    )
    .max(0) as u64)
}

pub fn fetch_online(
    title: &str,
    artist: &str,
    duration_ms: u64,
) -> Result<LyricsDocument, String> {
    let mut transport = ReqwestTransport::new().map_err(|error| error.to_string())?;
    let settings = HttpSettings {
        retries: 1,
        request_budget_ms: 12_000,
        ..HttpSettings::default()
    };
    let mut client = HttpClient::new(&mut transport, settings);
    let query = LyricsQuery {
        title: title.trim().to_owned(),
        artist: artist.trim().to_owned(),
        album: String::new(),
        duration_ms: i64::try_from(duration_ms).unwrap_or(i64::MAX),
    };
    let found = LrcLib::default().fetch(&mut client, &query).map_err(|error| match error {
        SourceError::LyricsNotFound => "LRCLIB: no match".to_owned(),
        SourceError::RateLimited { .. } => "LRCLIB: rate limited".to_owned(),
        SourceError::Network(error) => format!("LRCLIB: {}", error.message),
        other => other.to_string(),
    })?;
    if found.synced {
        let raw = write_lyrics(&found.lyrics);
        Ok(parse_lyrics_document(&raw, "LRCLIB"))
    } else {
        let raw = found
            .lyrics
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(parse_lyrics_document(&raw, "LRCLIB"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_stem_matches_the_frontend_key() {
        assert_eq!(path_stem("Music\\Song.MP3"), "music/song");
        assert_eq!(path_stem("./song (artist).lrc"), "song (artist)");
        assert_eq!(path_stem("Track.Name.with.dots.wav"), "track.name.with.dots");
    }

    #[test]
    fn lrc_parser_keeps_repeated_tags_fractions_and_offset() {
        let document = parse_lyrics_document(
            "\u{feff}[00:01.5][00:02.250]again\r\n[offset:+500]\n[00:03]third",
            "song.lrc",
        );
        assert!(document.synced);
        assert_eq!(document.source, "song.lrc");
        assert_eq!(
            document.lines,
            vec![
                LyricLineData {
                    time: Some(2000),
                    text: "again".to_owned()
                },
                LyricLineData {
                    time: Some(2750),
                    text: "again".to_owned()
                },
                LyricLineData {
                    time: Some(3500),
                    text: "third".to_owned()
                },
            ]
        );
    }

    #[test]
    fn plain_text_fallback_is_unsynced() {
        let document = parse_lyrics_document("first\r\nsecond", "song.txt");
        assert!(!document.synced);
        assert_eq!(
            document.lines,
            vec![
                LyricLineData {
                    time: None,
                    text: "first".to_owned()
                },
                LyricLineData {
                    time: None,
                    text: "second".to_owned()
                },
            ]
        );
        assert_eq!(active_line(&document, 5000, 0), None);
    }

    #[test]
    fn active_line_and_seek_respect_user_offset() {
        let document = parse_lyrics_document("[00:01]a\n[00:02]b\n", "song.lrc");
        assert_eq!(active_line(&document, 0, 0), Some(0));
        assert_eq!(active_line(&document, 1500, 0), Some(0));
        assert_eq!(active_line(&document, 2000, 0), Some(1));
        assert_eq!(active_line(&document, 2600, 600), Some(1));
        assert_eq!(active_line(&document, 0, -2000), Some(1));
        assert_eq!(lyric_seek_ms(&document, 1, 500), Some(2500));
        assert_eq!(lyric_seek_ms(&document, 0, -5000), Some(0));
    }
}
