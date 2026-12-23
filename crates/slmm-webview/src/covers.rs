//! Поиск обложки по названию трека и загрузка картинки.
//!
//! Основной источник — iTunes Search API; для русских и малоизвестных треков
//! дополнительно используются Deezer, Genius и Яндекс Музыка. Каждый источник
//! пробуется с полным запросом «название исполнитель» и только с названием:
//! так находятся треки с цензурированными названиями вроде `так по***`.
//! Сеть идёт только через [`HttpClient`] из `slmm-net`, поэтому разбор ответов,
//! выбор подходящего трека и проверка формата картинки тестируются на подставном
//! транспорте без интернета.

use serde::Deserialize;
use slmm_net::{HttpClient, HttpHeader, HttpOptions, QueryParam, build_query};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

const ITUNES_SEARCH_URL: &str = "https://itunes.apple.com/search";
const DEEZER_SEARCH_URL: &str = "https://api.deezer.com/search";
const GENIUS_SEARCH_URL: &str = "https://genius.com/api/search/multi";
const YANDEX_SEARCH_URL: &str = "https://api.music.yandex.net/search";
const SEARCH_LIMIT: &str = "10";
const DEEZER_LIMIT: &str = "10";
const YANDEX_PAGE_SIZE: &str = "5";
const MAX_ARTWORK_BYTES: usize = 8 << 20;
const ARTWORK_SIZE_SMALL: &str = "100x100bb";
const ARTWORK_SIZE_LARGE: &str = "600x600bb";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Совпадение исполнителя важно, но немного уступает точному названию:
/// версия с правильным артистом должна обгонять караоке-дубль.
const ARTIST_WEIGHT: u32 = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverQuery {
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverImage {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CoverCandidate {
    title: String,
    artist: String,
    artwork_url: String,
}

#[derive(Debug, Default, Deserialize)]
struct ItunesResponse {
    #[serde(default)]
    results: Vec<ItunesResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ItunesResult {
    track_name: Option<String>,
    artist_name: Option<String>,
    artwork_url_100: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct DeezerResponse {
    #[serde(default)]
    data: Vec<DeezerTrack>,
}

#[derive(Debug, Default, Deserialize)]
struct DeezerTrack {
    title: Option<String>,
    artist: Option<DeezerArtist>,
    album: Option<DeezerAlbum>,
}

#[derive(Debug, Default, Deserialize)]
struct DeezerArtist {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct DeezerAlbum {
    cover_xl: Option<String>,
    cover_big: Option<String>,
    cover_medium: Option<String>,
}

impl DeezerAlbum {
    fn artwork_url(&self) -> Option<&str> {
        [&self.cover_xl, &self.cover_big, &self.cover_medium]
            .into_iter()
            .filter_map(|url| url.as_deref())
            .map(str::trim)
            .find(|url| !url.is_empty())
    }
}

#[derive(Debug, Default, Deserialize)]
struct GeniusResponse {
    #[serde(default)]
    response: GeniusResponseBody,
}

#[derive(Debug, Default, Deserialize)]
struct GeniusResponseBody {
    #[serde(default)]
    sections: Vec<GeniusSection>,
}

#[derive(Debug, Default, Deserialize)]
struct GeniusSection {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    hits: Vec<GeniusHit>,
}

#[derive(Debug, Default, Deserialize)]
struct GeniusHit {
    #[serde(default)]
    result: GeniusResult,
}

#[derive(Debug, Default, Deserialize)]
struct GeniusResult {
    title: Option<String>,
    primary_artist: Option<GeniusArtist>,
    artist_names: Option<String>,
    song_art_image_url: Option<String>,
    song_art_image_thumbnail_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct GeniusArtist {
    name: Option<String>,
}

impl GeniusResult {
    fn artist_name(&self) -> String {
        self.primary_artist
            .as_ref()
            .and_then(|artist| artist.name.clone())
            .or_else(|| self.artist_names.clone())
            .unwrap_or_default()
    }

    fn artwork_url(&self) -> Option<&str> {
        [&self.song_art_image_url, &self.song_art_image_thumbnail_url]
            .into_iter()
            .filter_map(|url| url.as_deref())
            .map(str::trim)
            .find(|url| !url.is_empty())
    }
}

#[derive(Debug, Default, Deserialize)]
struct YandexResponse {
    result: Option<YandexResult>,
}

#[derive(Debug, Default, Deserialize)]
struct YandexResult {
    #[serde(default)]
    tracks: YandexTracks,
}

#[derive(Debug, Default, Deserialize)]
struct YandexTracks {
    #[serde(default)]
    results: Vec<YandexTrack>,
}

#[derive(Debug, Default, Deserialize)]
struct YandexTrack {
    title: Option<String>,
    #[serde(default)]
    artists: Vec<YandexArtist>,
    #[serde(default)]
    albums: Vec<YandexAlbum>,
}

#[derive(Debug, Default, Deserialize)]
struct YandexArtist {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct YandexAlbum {
    #[serde(rename = "coverUri")]
    cover_uri: Option<String>,
}

impl YandexTrack {
    fn artist_name(&self) -> String {
        self.artists
            .iter()
            .filter_map(|artist| artist.name.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn artwork_url(&self) -> Option<String> {
        self.albums
            .iter()
            .filter_map(|album| album.cover_uri.as_deref())
            .map(str::trim)
            .find(|uri| !uri.is_empty())
            .map(yandex_cover_url)
    }
}

type SearchFn = fn(&mut HttpClient<'_>, &str) -> Result<Vec<CoverCandidate>, String>;

/// Находит обложку по названию и исполнителю и скачивает её в память.
pub fn fetch(client: &mut HttpClient<'_>, query: &CoverQuery) -> Result<CoverImage, String> {
    let title = query.title.trim();
    if title.is_empty() {
        return Err("Не указано название трека".to_owned());
    }
    let artist = query.artist.trim();
    let terms = search_terms(title, artist);
    let sources: [SearchFn; 4] = [search_itunes, search_deezer, search_genius, search_yandex];
    let mut attempted = HashSet::new();
    let mut lookup_error = None;
    let mut download_error = None;
    for search in sources {
        for term in &terms {
            let candidates = match search(client, term) {
                Ok(candidates) => candidates,
                Err(error) => {
                    lookup_error = Some(error);
                    continue;
                }
            };
            let Some(candidate) = select_candidate(&candidates, title, artist) else {
                continue;
            };
            if !attempted.insert(candidate.artwork_url.clone()) {
                continue;
            }
            match download_candidate(client, candidate) {
                Ok(image) => return Ok(image),
                Err(error) => download_error = Some(error),
            }
        }
    }
    Err(download_error
        .or(lookup_error)
        .unwrap_or_else(|| "Обложка не найдена".to_owned()))
}

fn search_terms(title: &str, artist: &str) -> Vec<String> {
    let title = title.trim();
    let artist = artist.trim();
    if artist.is_empty() {
        return vec![title.to_owned()];
    }
    vec![format!("{title} {artist}"), title.to_owned()]
}

fn search_term(term: &str) -> String {
    term.trim().to_owned()
}

fn search_itunes(client: &mut HttpClient<'_>, term: &str) -> Result<Vec<CoverCandidate>, String> {
    let params = [
        QueryParam::new("term", search_term(term)),
        QueryParam::new("media", "music"),
        QueryParam::new("entity", "song"),
        QueryParam::new("limit", SEARCH_LIMIT),
    ];
    let url = format!("{ITUNES_SEARCH_URL}?{}", build_query(&params));
    let response = client
        .get(&url, HttpOptions::default())
        .map_err(|error| format!("Поиск обложки (iTunes): {error}"))?;
    let parsed: ItunesResponse = serde_json::from_str(&response.body)
        .map_err(|error| format!("Поиск обложки (iTunes): {error}"))?;
    Ok(parsed
        .results
        .into_iter()
        .filter_map(|result| {
            let artwork = result.artwork_url_100.as_deref()?.trim();
            if artwork.is_empty() {
                return None;
            }
            Some(CoverCandidate {
                title: result.track_name.unwrap_or_default(),
                artist: result.artist_name.unwrap_or_default(),
                artwork_url: larger_artwork_url(artwork),
            })
        })
        .collect())
}

fn search_deezer(client: &mut HttpClient<'_>, term: &str) -> Result<Vec<CoverCandidate>, String> {
    let params = [
        QueryParam::new("q", search_term(term)),
        QueryParam::new("limit", DEEZER_LIMIT),
    ];
    let url = format!("{DEEZER_SEARCH_URL}?{}", build_query(&params));
    let options = HttpOptions {
        headers: vec![
            HttpHeader::new("User-Agent", BROWSER_USER_AGENT),
            HttpHeader::new("Accept", "application/json"),
        ],
        ..HttpOptions::default()
    };
    let response = client
        .get(&url, options)
        .map_err(|error| format!("Поиск обложки (Deezer): {error}"))?;
    let parsed: DeezerResponse = serde_json::from_str(&response.body)
        .map_err(|error| format!("Поиск обложки (Deezer): {error}"))?;
    Ok(parsed
        .data
        .into_iter()
        .filter_map(|track| {
            let album = track.album?;
            let artwork = album.artwork_url()?;
            Some(CoverCandidate {
                title: track.title.unwrap_or_default(),
                artist: track
                    .artist
                    .and_then(|artist| artist.name)
                    .unwrap_or_default(),
                artwork_url: artwork.to_owned(),
            })
        })
        .collect())
}

fn search_genius(client: &mut HttpClient<'_>, term: &str) -> Result<Vec<CoverCandidate>, String> {
    // Genius плохо ищет слова с «ё» в исходном написании.
    let term = search_term(term).replace('ё', "е").replace('Ё', "Е");
    let params = [QueryParam::new("q", term)];
    let url = format!("{GENIUS_SEARCH_URL}?{}", build_query(&params));
    let options = HttpOptions {
        headers: vec![
            HttpHeader::new("User-Agent", BROWSER_USER_AGENT),
            HttpHeader::new("Accept", "application/json, text/plain, */*"),
            HttpHeader::new("Accept-Language", "ru-RU,ru;q=0.9,en;q=0.8"),
            HttpHeader::new("Referer", "https://genius.com/"),
        ],
        ..HttpOptions::default()
    };
    let response = client
        .get(&url, options)
        .map_err(|error| format!("Поиск обложки (Genius): {error}"))?;
    let parsed: GeniusResponse = serde_json::from_str(&response.body)
        .map_err(|error| format!("Поиск обложки (Genius): {error}"))?;
    Ok(parsed
        .response
        .sections
        .into_iter()
        .filter(|section| matches!(section.kind.as_str(), "song" | "top_hit"))
        .flat_map(|section| section.hits)
        .filter_map(|hit| {
            let result = hit.result;
            let artwork = result.artwork_url()?.to_owned();
            let artist = result.artist_name();
            Some(CoverCandidate {
                title: result.title.unwrap_or_default(),
                artist,
                artwork_url: artwork,
            })
        })
        .collect())
}

fn search_yandex(client: &mut HttpClient<'_>, term: &str) -> Result<Vec<CoverCandidate>, String> {
    let params = [
        QueryParam::new("text", search_term(term)),
        QueryParam::new("type", "all"),
        QueryParam::new("page", "0"),
        QueryParam::new("page-size", YANDEX_PAGE_SIZE),
    ];
    let url = format!("{YANDEX_SEARCH_URL}?{}", build_query(&params));
    let options = HttpOptions {
        headers: vec![
            HttpHeader::new("User-Agent", BROWSER_USER_AGENT),
            HttpHeader::new("Accept", "application/json"),
        ],
        ..HttpOptions::default()
    };
    let response = client
        .get(&url, options)
        .map_err(|error| format!("Поиск обложки (Яндекс Музыка): {error}"))?;
    let parsed: YandexResponse = serde_json::from_str(&response.body)
        .map_err(|error| format!("Поиск обложки (Яндекс Музыка): {error}"))?;
    let tracks = parsed
        .result
        .map(|result| result.tracks.results)
        .unwrap_or_default();
    Ok(tracks
        .into_iter()
        .filter_map(|track| {
            let artwork = track.artwork_url()?;
            Some(CoverCandidate {
                title: track.title.clone().unwrap_or_default(),
                artist: track.artist_name(),
                artwork_url: artwork,
            })
        })
        .collect())
}

fn yandex_cover_url(uri: &str) -> String {
    let uri = uri.trim();
    let base = if uri.starts_with("//") {
        format!("https:{uri}")
    } else if uri.starts_with("http://") || uri.starts_with("https://") {
        uri.to_owned()
    } else {
        format!("https://{uri}")
    };
    match base.strip_suffix("%%") {
        Some(prefix) => format!("{prefix}orig"),
        None => base,
    }
}

fn download_candidate(
    client: &mut HttpClient<'_>,
    candidate: &CoverCandidate,
) -> Result<CoverImage, String> {
    let bytes = download_bytes(client, &candidate.artwork_url, MAX_ARTWORK_BYTES)
        .map_err(|error| format!("Загрузка обложки: {error}"))?;
    let extension = image_extension(&bytes).ok_or_else(|| {
        "Сервис вернул файл, который не является обложкой JPG, PNG или WebP".to_owned()
    })?;
    Ok(CoverImage { bytes, extension })
}

fn select_candidate<'a>(
    candidates: &'a [CoverCandidate],
    title: &str,
    artist: &str,
) -> Option<&'a CoverCandidate> {
    let title_key = normalize(title);
    let artist_key = normalize(artist);
    if title_key.is_empty() {
        return None;
    }
    let require_artist = !artist_key.is_empty();
    let mut best: Option<(u32, &CoverCandidate)> = None;
    for candidate in candidates {
        if candidate.artwork_url.trim().is_empty() {
            continue;
        }
        let candidate_title = normalize(&candidate.title);
        let title_score = title_match_score(&title_key, &candidate_title);
        if title_score == 0 {
            continue;
        }
        let candidate_artist = normalize(&candidate.artist);
        let artist_score = artist_match_score(&artist_key, &candidate_artist);
        if require_artist && artist_score == 0 {
            continue;
        }
        let score = title_score * 10 + artist_score * ARTIST_WEIGHT;
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn title_match_score(query: &str, candidate: &str) -> u32 {
    if query.is_empty() || candidate.is_empty() {
        0
    } else if query == candidate {
        4
    } else if candidate.contains(query) || query.contains(candidate) {
        3
    } else {
        0
    }
}

fn artist_match_score(query: &str, candidate: &str) -> u32 {
    if query.is_empty() || candidate.is_empty() {
        return 0;
    }
    if query == candidate {
        return 3;
    }
    if candidate.contains(query) || query.contains(candidate) {
        return 2;
    }
    let query_words = query.split_whitespace().collect::<Vec<_>>();
    let candidate_words = candidate.split_whitespace().collect::<Vec<_>>();
    if query_words.is_empty() || candidate_words.is_empty() {
        return 0;
    }
    let matched = query_words
        .iter()
        .filter(|word| {
            candidate_words
                .iter()
                .any(|candidate_word| words_match(word, candidate_word))
        })
        .count();
    if matched == 0 {
        0
    } else if matched == query_words.len() {
        2
    } else {
        1
    }
}

fn words_match(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let left_chars = left.chars().collect::<Vec<_>>();
    let right_chars = right.chars().collect::<Vec<_>>();
    let (shorter, longer) = if left_chars.len() <= right_chars.len() {
        (&left_chars, &right_chars)
    } else {
        (&right_chars, &left_chars)
    };
    if shorter.len() >= 3
        && longer.len() >= 4
        && (longer.starts_with(shorter.as_slice()) || shorter.starts_with(longer.as_slice()))
    {
        return true;
    }
    let longest = longer.len();
    if longest < 5 || shorter.len() + 2 < longest {
        return false;
    }
    let limit = if longest >= 6 { 2 } else { 1 };
    levenshtein(left_chars.as_slice(), right_chars.as_slice()) <= limit
}

fn levenshtein(left: &[char], right: &[char]) -> usize {
    let mut previous = (0..=right.len()).collect::<Vec<_>>();
    let mut current = vec![0; right.len() + 1];
    for (row, left_char) in left.iter().enumerate() {
        current[0] = row + 1;
        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

fn normalize(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut space = true;
    for symbol in text.chars().flat_map(char::to_lowercase) {
        let symbol = if symbol == 'ё' { 'е' } else { symbol };
        if symbol.is_alphanumeric() {
            normalized.push(symbol);
            space = false;
        } else if !space {
            normalized.push(' ');
            space = true;
        }
    }
    if normalized.ends_with(' ') {
        normalized.pop();
    }
    normalized
}

fn larger_artwork_url(url: &str) -> String {
    url.replace(ARTWORK_SIZE_SMALL, ARTWORK_SIZE_LARGE)
}

/// `HttpClient::get` хранит тело как строку, поэтому картинку качаем через
/// `download` во временный файл и читаем байты оттуда.
fn download_bytes(client: &mut HttpClient<'_>, url: &str, limit: usize) -> Result<Vec<u8>, String> {
    static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("slmr-cover-{}-{sequence}.tmp", std::process::id()));
    let result = client.download(
        url,
        &path,
        HttpOptions {
            max_body_bytes: limit,
            headers: vec![HttpHeader::new("User-Agent", BROWSER_USER_AGENT)],
            ..HttpOptions::default()
        },
    );
    let bytes = match result {
        Ok(_) => std::fs::read(&path).map_err(|error| format!("{error}")),
        Err(error) => Err(format!("{error}")),
    };
    let _ = std::fs::remove_file(&path);
    bytes
}

fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slmm_net::{HttpRequest, HttpSettings, Transport, TransportError};

    struct TestTransport {
        routes: Vec<(String, u16, Vec<u8>)>,
        requests: Vec<String>,
        status: u16,
        body: Vec<u8>,
        offset: usize,
    }

    impl TestTransport {
        fn new() -> Self {
            Self {
                routes: Vec::new(),
                requests: Vec::new(),
                status: 404,
                body: Vec::new(),
                offset: 0,
            }
        }

        fn route(mut self, prefix: &str, status: u16, body: impl Into<Vec<u8>>) -> Self {
            self.routes.push((prefix.to_owned(), status, body.into()));
            self
        }
    }

    impl Transport for TestTransport {
        fn open(&mut self, request: &HttpRequest) -> Result<(), TransportError> {
            self.requests.push(request.url.clone());
            let route = self
                .routes
                .iter()
                .filter(|(prefix, _, _)| request.url.starts_with(prefix))
                .max_by_key(|(prefix, _, _)| prefix.len());
            match route {
                Some((_, status, body)) => {
                    self.status = *status;
                    self.body = body.clone();
                }
                None => {
                    self.status = 404;
                    self.body.clear();
                }
            }
            self.offset = 0;
            Ok(())
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError> {
            let rest = &self.body[self.offset..];
            let count = rest.len().min(buffer.len());
            buffer[..count].copy_from_slice(&rest[..count]);
            self.offset += count;
            Ok(count)
        }

        fn status(&self) -> u16 {
            self.status
        }

        fn header(&self, _name: &str) -> Option<String> {
            None
        }

        fn headers(&self) -> Vec<slmm_net::HttpHeader> {
            Vec::new()
        }

        fn close(&mut self) {}
    }

    fn test_client(transport: &mut TestTransport) -> HttpClient<'_> {
        HttpClient::new(
            transport,
            HttpSettings {
                retries: 0,
                ..HttpSettings::default()
            },
        )
    }

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    const JPG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F'];
    const EMPTY_ITUNES: &str = r#"{"resultCount":0,"results":[]}"#;
    const EMPTY_DEEZER: &str = r#"{"data":[]}"#;
    const EMPTY_GENIUS: &str = r#"{"response":{"sections":[]}}"#;

    #[test]
    fn searches_by_title_and_artist_and_downloads_larger_artwork() {
        let body = serde_json::json!({
            "resultCount": 2,
            "results": [
                {
                    "trackName": "One More Time",
                    "artistName": "Karaoke Band",
                    "artworkUrl100": "https://cdn.example/karaoke/100x100bb.jpg"
                },
                {
                    "trackName": "One More Time (Live)",
                    "artistName": "Daft Punk",
                    "artworkUrl100": "https://cdn.example/one/100x100bb.jpg"
                }
            ]
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, body.to_string())
            .route("https://cdn.example/one/600x600bb.jpg", 200, PNG);
        let query = CoverQuery {
            title: "One More Time".to_owned(),
            artist: "Daft Punk".to_owned(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.extension, "png");
        assert_eq!(image.bytes, PNG);
        assert_eq!(transport.requests.len(), 2);
        assert!(transport.requests[0].starts_with("https://itunes.apple.com/search?"));
        assert!(transport.requests[0].contains("term=One+More+Time+Daft+Punk"));
        assert_eq!(
            transport.requests[1],
            "https://cdn.example/one/600x600bb.jpg"
        );
    }

    #[test]
    fn works_with_title_only_and_jpeg_artwork() {
        let body = serde_json::json!({
            "results": [
                {
                    "trackName": "Ночная песня",
                    "artistName": "Кто-то",
                    "artworkUrl100": "https://cdn.example/night/100x100bb.jpg"
                }
            ]
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, body.to_string())
            .route("https://cdn.example/night/600x600bb.jpg", 200, JPG);
        let query = CoverQuery {
            title: "ночная песня".to_owned(),
            artist: String::new(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.extension, "jpg");
        assert_eq!(image.bytes, JPG);
        assert!(transport.requests[0].contains("term=%D0%BD%D0%BE%D1%87%D0%BD%D0%B0%D1%8F"));
    }

    #[test]
    fn rejects_wrong_artist_then_falls_back_to_deezer_for_russian_tracks() {
        let itunes = serde_json::json!({
            "results": [{
                "trackName": "pedobear",
                "artistName": "Karaoke Band",
                "artworkUrl100": "https://cdn.example/wrong/100x100bb.jpg"
            }]
        });
        let deezer = serde_json::json!({
            "data": [
                {
                    "title": "автозаправка",
                    "artist": { "name": "тёмный принц" },
                    "album": { "cover_xl": "https://cdn.example/wrong/1000x1000.jpg" }
                },
                {
                    "title": "pedobear›⩊‹",
                    "artist": { "name": "тёмный принц" },
                    "album": { "cover_xl": "https://cdn.example/pedobear/1000x1000.jpg" }
                }
            ]
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, itunes.to_string())
            .route("https://api.deezer.com/search?", 200, deezer.to_string())
            .route("https://cdn.example/pedobear/1000x1000.jpg", 200, PNG);
        let query = CoverQuery {
            title: "pedobear".to_owned(),
            artist: "темный принц".to_owned(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.bytes, PNG);
        assert_eq!(transport.requests.len(), 4);
        assert!(transport.requests[0].starts_with("https://itunes.apple.com/search?"));
        assert!(transport.requests[1].starts_with("https://itunes.apple.com/search?"));
        assert!(transport.requests[2].starts_with("https://api.deezer.com/search?"));
        assert!(transport.requests[3].ends_with("/pedobear/1000x1000.jpg"));
    }

    #[test]
    fn falls_back_to_genius_when_deezer_has_no_match() {
        let deezer = serde_json::json!({
            "data": [{
                "title": "Другая песня",
                "artist": { "name": "Кто-то" },
                "album": { "cover_xl": "https://cdn.example/other.jpg" }
            }]
        });
        let genius = serde_json::json!({
            "response": {
                "sections": [
                    {
                        "type": "top_hit",
                        "hits": [{
                            "result": {
                                "title": "пьяный (drunk)*",
                                "primary_artist": { "name": "тёмный принц (darkprinceee)" },
                                "song_art_image_url": "https://cdn.example/drunk.png"
                            }
                        }]
                    },
                    {
                        "type": "song",
                        "hits": [{
                            "result": {
                                "title": "пьяный (drunk)*",
                                "primary_artist": { "name": "тёмный принц (darkprinceee)" },
                                "song_art_image_url": "https://cdn.example/drunk.png"
                            }
                        }]
                    }
                ]
            }
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, EMPTY_ITUNES)
            .route("https://api.deezer.com/search?", 200, deezer.to_string())
            .route(
                "https://genius.com/api/search/multi?",
                200,
                genius.to_string(),
            )
            .route("https://cdn.example/drunk.png", 200, PNG);
        let query = CoverQuery {
            title: "пьяный".to_owned(),
            artist: "темынй принц".to_owned(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.bytes, PNG);
        assert_eq!(transport.requests.len(), 6);
        assert!(transport.requests[4].starts_with("https://genius.com/api/search/multi?"));
        assert!(transport.requests[4].contains("q=%D0%BF%D1%8C%D1%8F%D0%BD%D1%8B%D0%B9"));
    }

    #[test]
    fn uses_title_only_query_for_masked_tracks_and_prefers_lrc_match() {
        let unrelated = serde_json::json!({
            "response": {
                "sections": [{
                    "type": "top_hit",
                    "hits": [{
                        "result": {
                            "title": "AHAHAHAHAHA",
                            "primary_artist": { "name": "1d9ntkn6w" },
                            "song_art_image_url": "https://cdn.example/unrelated.png"
                        }
                    }]
                }]
            }
        });
        let masked = serde_json::json!({
            "response": {
                "sections": [{
                    "type": "song",
                    "hits": [{
                        "result": {
                            "title": "masked***",
                            "primary_artist": { "name": "madk1d" },
                            "song_art_image_url": "https://cdn.example/masked.jpg"
                        }
                    }]
                }]
            }
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, EMPTY_ITUNES)
            .route("https://api.deezer.com/search?", 200, EMPTY_DEEZER)
            .route(
                "https://genius.com/api/search/multi?q=masked+madk1d",
                200,
                unrelated.to_string(),
            )
            .route(
                "https://genius.com/api/search/multi?",
                200,
                masked.to_string(),
            )
            .route("https://cdn.example/masked.jpg", 200, JPG);
        let query = CoverQuery {
            title: "masked".to_owned(),
            artist: "madk1d".to_owned(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.extension, "jpg");
        assert!(transport.requests.iter().any(|request| {
            request.starts_with("https://genius.com/api/search/multi?q=masked&")
                || request == "https://genius.com/api/search/multi?q=masked"
        }));
        assert_eq!(
            transport.requests.last().unwrap(),
            "https://cdn.example/masked.jpg"
        );
    }

    #[test]
    fn falls_back_to_yandex_music_and_rewrites_cover_uri() {
        let yandex = serde_json::json!({
            "result": {
                "tracks": {
                    "results": [{
                        "title": "ДИНАСТИЯ",
                        "artists": [
                            { "name": "VILLIAN" },
                            { "name": "madk1d" }
                        ],
                        "albums": [{
                            "coverUri": "avatars.yandex.net/get-music-content/1/2/%%"
                        }]
                    }]
                }
            }
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, EMPTY_ITUNES)
            .route("https://api.deezer.com/search?", 200, EMPTY_DEEZER)
            .route("https://genius.com/api/search/multi?", 200, EMPTY_GENIUS)
            .route(
                "https://api.music.yandex.net/search?",
                200,
                yandex.to_string(),
            )
            .route(
                "https://avatars.yandex.net/get-music-content/1/2/orig",
                200,
                JPG,
            );
        let query = CoverQuery {
            title: "династия".to_owned(),
            artist: "VILLIAN, madk1d".to_owned(),
        };
        let image = fetch(&mut test_client(&mut transport), &query).unwrap();
        assert_eq!(image.bytes, JPG);
        assert_eq!(
            transport.requests.last().unwrap(),
            "https://avatars.yandex.net/get-music-content/1/2/orig"
        );
        assert!(
            transport
                .requests
                .iter()
                .any(|request| { request.starts_with("https://api.music.yandex.net/search?") })
        );
        assert_eq!(
            yandex_cover_url("//avatars.yandex.net/a/%%"),
            "https://avatars.yandex.net/a/orig"
        );
        assert_eq!(
            yandex_cover_url("https://cdn.example/a.jpg"),
            "https://cdn.example/a.jpg"
        );
    }

    #[test]
    fn rejects_missing_matches_and_non_image_artwork() {
        let mut transport = TestTransport::new()
            .route(
                "https://itunes.apple.com/search?",
                200,
                r#"{"results":[{"trackName":"Other Song","artworkUrl100":"https://cdn.example/x.jpg"}]}"#,
            )
            .route("https://api.deezer.com/search?", 200, EMPTY_DEEZER)
            .route("https://genius.com/api/search/multi?", 200, EMPTY_GENIUS)
            .route("https://api.music.yandex.net/search?", 200, r#"{"result":null}"#);
        let query = CoverQuery {
            title: "Missing Song".to_owned(),
            artist: String::new(),
        };
        assert!(fetch(&mut test_client(&mut transport), &query).is_err());

        let body = serde_json::json!({
            "results": [{
                "trackName": "Missing Song",
                "artworkUrl100": "https://cdn.example/song/100x100bb.jpg"
            }]
        });
        let mut transport = TestTransport::new()
            .route("https://itunes.apple.com/search?", 200, body.to_string())
            .route("https://api.deezer.com/search?", 200, EMPTY_DEEZER)
            .route("https://genius.com/api/search/multi?", 200, EMPTY_GENIUS)
            .route(
                "https://api.music.yandex.net/search?",
                200,
                r#"{"result":null}"#,
            )
            .route(
                "https://cdn.example/song/600x600bb.jpg",
                200,
                b"<html>not an image</html>",
            );
        let error = fetch(&mut test_client(&mut transport), &query).unwrap_err();
        assert!(error.contains("JPG, PNG или WebP"));
    }

    #[test]
    fn prefers_matching_artist_over_exact_title_from_another_artist() {
        let candidates = vec![
            CoverCandidate {
                title: "One More Time".to_owned(),
                artist: "Karaoke Band".to_owned(),
                artwork_url: "https://cdn.example/karaoke.jpg".to_owned(),
            },
            CoverCandidate {
                title: "One More Time (Live)".to_owned(),
                artist: "Daft Punk".to_owned(),
                artwork_url: "https://cdn.example/daft.jpg".to_owned(),
            },
        ];
        let selected = select_candidate(&candidates, "One More Time", "Daft Punk").unwrap();
        assert_eq!(selected.artwork_url, "https://cdn.example/daft.jpg");
        assert!(select_candidate(&candidates[..1], "One More Time", "Daft Punk").is_none());
        assert_eq!(
            select_candidate(&candidates[..1], "One More Time", "")
                .unwrap()
                .artwork_url,
            "https://cdn.example/karaoke.jpg"
        );

        let russian = vec![CoverCandidate {
            title: "так похуй".to_owned(),
            artist: "madk1d".to_owned(),
            artwork_url: "https://cdn.example/madk1d.jpg".to_owned(),
        }];
        let selected = select_candidate(&russian, "так похуй", "madk1d").unwrap();
        assert_eq!(selected.artwork_url, "https://cdn.example/madk1d.jpg");
    }

    #[test]
    fn matches_masked_titles_and_fuzzy_artist_aliases() {
        let masked = vec![CoverCandidate {
            title: "так по***".to_owned(),
            artist: "madk1d".to_owned(),
            artwork_url: "https://cdn.example/masked.jpg".to_owned(),
        }];
        assert_eq!(
            select_candidate(&masked, "так похуй", "madk1d")
                .unwrap()
                .artwork_url,
            "https://cdn.example/masked.jpg"
        );
        let aliased = vec![CoverCandidate {
            title: "пьяный (drunk)*".to_owned(),
            artist: "тёмный принц (darkprinceee)".to_owned(),
            artwork_url: "https://cdn.example/drunk.jpg".to_owned(),
        }];
        assert!(select_candidate(&aliased, "пьяный", "темынй принц").is_some());
        assert!(select_candidate(&aliased, "пьяный", "совсем другой").is_none());
        let multi = vec![CoverCandidate {
            title: "ДИНАСТИЯ".to_owned(),
            artist: "villian".to_owned(),
            artwork_url: "https://cdn.example/dynasty.jpg".to_owned(),
        }];
        assert!(select_candidate(&multi, "династия", "VILLIAN, madk1d").is_some());
    }

    #[test]
    fn normalizes_text_and_detects_image_formats() {
        assert_eq!(normalize("  Ёлка — Песня!  "), "елка песня");
        assert_eq!(normalize("pedobear›⩊‹"), "pedobear");
        assert_eq!(normalize("так по***"), "так по");
        assert_eq!(normalize("тёмный принц"), normalize("темный принц"));
        assert_eq!(image_extension(PNG), Some("png"));
        assert_eq!(image_extension(JPG), Some("jpg"));
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_extension(b"gif89a"), None);
        assert_eq!(
            larger_artwork_url("https://cdn.example/a/100x100bb.jpg"),
            "https://cdn.example/a/600x600bb.jpg"
        );
    }
}
