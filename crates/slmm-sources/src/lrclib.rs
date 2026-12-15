//! Синхронные тексты из [LRCLIB](https://lrclib.net). Сначала точный `/api/get` по
//! исполнителю, названию, альбому и длительности; если записи нет —
//! `/api/search` и лучшее совпадение. Каверы и ремиксы отсекаются.
//!
//! Кэш на диске и правило «один запрос на трек за сеанс» — забота приложения:
//! источник только спрашивает и разбирает ответ.

use serde::Deserialize;
use slmm_core::{LyricLine, Lyrics, parse_lyrics};
use slmm_net::{HttpClient, HttpErrorKind, HttpOptions, QueryParam, build_query};

use crate::SourceError;

pub const LRCLIB_URL: &str = "https://lrclib.net";

/// На строку обычного текста, когда длительность трека неизвестна.
const PLAIN_LINE_MS: i64 = 4_000;
/// Запись с расхождением длительности больше этого — другая версия трека.
const MAX_DURATION_GAP_MS: i64 = 10_000;
/// Слова в названии записи, которых нет в запросе: значит, это не тот трек.
const VARIANT_WORDS: [&str; 9] = [
    "remix",
    "cover",
    "live",
    "karaoke",
    "instrumental",
    "acoustic",
    "nightcore",
    "slowed",
    "sped up",
];

/// Что известно о треке. Пустое поле и `duration_ms = 0` — «неизвестно».
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LyricsQuery {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: i64,
}

/// Найденный текст. `synced = false` — метки расставлены равномерно по
/// длительности: приблизительно, зато экран не пустой.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLyrics {
    pub lyrics: Lyrics,
    pub synced: bool,
}

/// Запись LRCLIB. Любое поле может прийти как `null`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Record {
    track_name: Option<String>,
    artist_name: Option<String>,
    /// Секунды, иногда дробные.
    duration: Option<f64>,
    instrumental: Option<bool>,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Record {
    fn synced(&self) -> &str {
        self.synced_lyrics.as_deref().unwrap_or_default().trim()
    }

    fn plain(&self) -> &str {
        self.plain_lyrics.as_deref().unwrap_or_default().trim()
    }

    fn has_text(&self) -> bool {
        self.instrumental != Some(true) && !(self.synced().is_empty() && self.plain().is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LrcLib {
    /// Адрес сервиса без `/` в конце; в тестах — локальный мок.
    pub base_url: String,
}

impl Default for LrcLib {
    fn default() -> Self {
        Self {
            base_url: LRCLIB_URL.to_owned(),
        }
    }
}

impl LrcLib {
    /// Не больше двух запросов: `/api/get`, затем `/api/search`.
    /// `429` — [`SourceError::RateLimited`], ничего не нашлось —
    /// [`SourceError::LyricsNotFound`].
    pub fn fetch(
        &self,
        client: &mut HttpClient<'_>,
        query: &LyricsQuery,
    ) -> Result<FoundLyrics, SourceError> {
        let title = query.title.trim();
        if title.is_empty() {
            return Err(SourceError::LyricsNotFound);
        }
        let artist = query.artist.trim();
        let album = query.album.trim();

        // `/api/get` требует все четыре поля; без них сразу поиск.
        if !artist.is_empty() && !album.is_empty() && query.duration_ms > 0 {
            let params = [
                QueryParam::new("track_name", title),
                QueryParam::new("artist_name", artist),
                QueryParam::new("album_name", album),
                QueryParam::new("duration", (query.duration_ms / 1000).to_string()),
            ];
            match self.request::<Record>(client, "get", &params) {
                Ok(record) if record.has_text() => {
                    return Ok(to_lyrics(&record, query.duration_ms));
                }
                Ok(_) => {}
                Err(SourceError::Network(error)) if error.kind == HttpErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }

        let mut params = vec![QueryParam::new("track_name", title)];
        if !artist.is_empty() {
            params.push(QueryParam::new("artist_name", artist));
        }
        let records: Vec<Record> = self.request(client, "search", &params)?;
        records
            .iter()
            .filter(|record| record.has_text())
            .filter_map(|record| match_score(query, record).map(|score| (score, record)))
            .max_by_key(|(score, _)| *score)
            .map(|(_, record)| to_lyrics(record, query.duration_ms))
            .ok_or(SourceError::LyricsNotFound)
    }

    fn request<T: for<'de> Deserialize<'de>>(
        &self,
        client: &mut HttpClient<'_>,
        endpoint: &str,
        params: &[QueryParam],
    ) -> Result<T, SourceError> {
        let url = format!("{}/api/{endpoint}?{}", self.base_url, build_query(params));
        let body = client.get(&url, HttpOptions::default())?.body;
        serde_json::from_str(&body)
            .map_err(|error| SourceError::BadResponse(format!("LRCLIB /api/{endpoint}: {error}")))
    }
}

/// Оценка совпадения записи с запросом. `None` — запись точно не та:
/// другое название, другой исполнитель, ремикс или длительность не та.
fn match_score(query: &LyricsQuery, record: &Record) -> Option<u32> {
    let query_title = normalize(&query.title);
    let record_title = normalize(record.track_name.as_deref().unwrap_or_default());
    let mut score = similarity(&query_title, &record_title, 50, 25)?;

    let padded_query = format!(" {query_title} ");
    let padded_record = format!(" {record_title} ");
    for word in VARIANT_WORDS {
        let word = format!(" {word} ");
        if padded_record.contains(&word) && !padded_query.contains(&word) {
            return None;
        }
    }

    let query_artist = normalize(&query.artist);
    if !query_artist.is_empty() {
        let record_artist = normalize(record.artist_name.as_deref().unwrap_or_default());
        score += similarity(&query_artist, &record_artist, 30, 20)?;
    }

    if let (true, Some(seconds)) = (query.duration_ms > 0, record.duration) {
        let gap = ((seconds * 1000.0).round() as i64 - query.duration_ms).abs();
        score += match gap {
            0..=2_000 => 20,
            2_001..=5_000 => 10,
            _ if gap <= MAX_DURATION_GAP_MS => 0,
            _ => return None,
        };
    }
    if !record.synced().is_empty() {
        score += 5;
    }
    Some(score)
}

/// `exact` — строки равны, `partial` — одна содержит другую целыми словами
/// («Song (feat. X)» и «Song», «A, B» и «A»).
fn similarity(left: &str, right: &str, exact: u32, partial: u32) -> Option<u32> {
    if left.is_empty() || right.is_empty() {
        return None;
    }
    if left == right {
        return Some(exact);
    }
    let (left, right) = (format!(" {left} "), format!(" {right} "));
    (left.contains(&right) || right.contains(&left)).then_some(partial)
}

/// Нижний регистр, буквы и цифры любого алфавита, остальное — один пробел.
fn normalize(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn to_lyrics(record: &Record, duration_ms: i64) -> FoundLyrics {
    let synced = parse_lyrics(record.synced());
    if !synced.lines.is_empty() {
        return FoundLyrics {
            lyrics: synced,
            synced: true,
        };
    }
    let lines: Vec<&str> = record
        .plain()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let count = i64::try_from(lines.len()).unwrap_or(i64::MAX).max(1);
    let total = match (duration_ms, record.duration) {
        (ms, _) if ms > 0 => ms,
        (_, Some(seconds)) if seconds > 0.0 => (seconds * 1000.0).round() as i64,
        _ => PLAIN_LINE_MS * count,
    };
    let lyrics = Lyrics {
        lines: (0_i64..)
            .zip(lines)
            .map(|(index, text)| LyricLine {
                time: total * index / count,
                text: text.to_owned(),
            })
            .collect(),
        ..Lyrics::default()
    };
    FoundLyrics {
        lyrics,
        synced: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockTransport, client};
    use slmm_net::HttpHeader;

    const GET: &str = "https://lrclib.test/api/get?";
    const SEARCH: &str = "https://lrclib.test/api/search?";

    fn lrclib() -> LrcLib {
        LrcLib {
            base_url: "https://lrclib.test".to_owned(),
        }
    }

    fn full_query() -> LyricsQuery {
        LyricsQuery {
            title: "First Light".to_owned(),
            artist: "Demo Artist".to_owned(),
            album: "Dawn".to_owned(),
            duration_ms: 200_400,
        }
    }

    fn record(title: &str, artist: &str, duration: f64, synced: &str) -> String {
        serde_json::json!({
            "id": 1,
            "trackName": title,
            "artistName": artist,
            "albumName": null,
            "duration": duration,
            "instrumental": false,
            "plainLyrics": "one\ntwo",
            "syncedLyrics": synced,
        })
        .to_string()
    }

    #[test]
    fn exact_get_wins_without_search() {
        let body = record(
            "First Light",
            "Demo Artist",
            200.0,
            "[00:01.00]one\n[00:02.50]two",
        );
        let mut transport = MockTransport::default().route(GET, 200, body);
        let found = lrclib()
            .fetch(&mut client(&mut transport), &full_query())
            .expect("текст найден");
        assert!(found.synced);
        assert_eq!(found.lyrics.lines.len(), 2);
        assert_eq!(found.lyrics.lines[1].time, 2_500);
        assert_eq!(transport.requests.len(), 1);
        assert_eq!(
            transport.requests[0],
            "https://lrclib.test/api/get?track_name=First+Light&artist_name=Demo+Artist\
             &album_name=Dawn&duration=200"
        );
    }

    #[test]
    fn falls_back_to_search_and_skips_remixes() {
        let results = format!(
            "[{},{},{}]",
            record(
                "First Light (Remix)",
                "Demo Artist",
                200.0,
                "[00:01.00]remix"
            ),
            record("First Light", "Someone Else", 200.0, "[00:01.00]other"),
            record(
                "First Light",
                "Demo Artist feat. X",
                201.0,
                "[00:03.00]right"
            ),
        );
        let mut transport = MockTransport::default()
            .route(GET, 404, r#"{"code":404,"name":"TrackNotFound"}"#)
            .route(SEARCH, 200, results);
        let found = lrclib()
            .fetch(&mut client(&mut transport), &full_query())
            .expect("текст найден");
        assert_eq!(found.lyrics.lines[0].text, "right");
        assert_eq!(transport.requests.len(), 2);
    }

    #[test]
    fn wrong_duration_is_not_a_match() {
        let results = format!(
            "[{}]",
            record("First Light", "Demo Artist", 260.0, "[00:01.00]x")
        );
        let mut transport = MockTransport::default().route(SEARCH, 200, results);
        let query = LyricsQuery {
            album: String::new(),
            ..full_query()
        };
        let result = lrclib().fetch(&mut client(&mut transport), &query);
        assert!(matches!(result, Err(SourceError::LyricsNotFound)));
        // Без альбома `/api/get` не запрашивается.
        assert!(transport.requests[0].starts_with(SEARCH));
    }

    #[test]
    fn plain_text_is_spread_over_duration() {
        let body = serde_json::json!({
            "trackName": "First Light",
            "artistName": "Demo Artist",
            "duration": 200.0,
            "plainLyrics": "one\n\ntwo\nthree\nfour",
            "syncedLyrics": null,
        })
        .to_string();
        let mut transport = MockTransport::default().route(GET, 200, body);
        let found = lrclib()
            .fetch(&mut client(&mut transport), &full_query())
            .expect("текст найден");
        assert!(!found.synced);
        let times: Vec<i64> = found.lyrics.lines.iter().map(|line| line.time).collect();
        assert_eq!(times, vec![0, 50_100, 100_200, 150_300]);
    }

    #[test]
    fn instrumental_and_empty_results_mean_not_found() {
        let instrumental = serde_json::json!({
            "trackName": "First Light", "artistName": "Demo Artist", "instrumental": true,
        })
        .to_string();
        let mut transport = MockTransport::default()
            .route(GET, 200, instrumental)
            .route(SEARCH, 200, "[]");
        let result = lrclib().fetch(&mut client(&mut transport), &full_query());
        assert!(matches!(result, Err(SourceError::LyricsNotFound)));
    }

    #[test]
    fn rate_limit_is_reported_with_wait() {
        let mut transport = MockTransport::default().route_with_header(
            GET,
            429,
            HttpHeader::new("Retry-After", "12"),
        );
        let result = lrclib().fetch(&mut client(&mut transport), &full_query());
        assert!(matches!(
            result,
            Err(SourceError::RateLimited { seconds: Some(12) })
        ));
    }

    #[test]
    fn broken_json_is_bad_response() {
        let mut transport = MockTransport::default().route(SEARCH, 200, "<html>");
        let query = LyricsQuery {
            title: "x".to_owned(),
            ..LyricsQuery::default()
        };
        let result = lrclib().fetch(&mut client(&mut transport), &query);
        assert!(matches!(result, Err(SourceError::BadResponse(_))));
    }

    #[test]
    fn normalize_ignores_case_and_punctuation() {
        assert_eq!(normalize("  Привет, МИР! (Live) "), "привет мир live");
    }
}
