//! Разбор ссылок на музыкальные платформы: по строке определяем источник и
//! вытаскиваем id там, где он есть в самой ссылке.
//!
//! Порт `src/core/source_link.h`.

/// Источник трека. `Unknown` — ссылка не распознана.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Local,
    Deezer,
    Spotify,
    #[default]
    Unknown,
}

impl SourceKind {
    /// Имя в настройках и в `config.json`; оно же уходит в сетевой слой.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Deezer => "deezer",
            Self::Spotify => "spotify",
            Self::Unknown => "unknown",
        }
    }

    /// Источник по имени из файла. Неизвестное имя — `None`, вызывающий решает,
    /// что поставить вместо него.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "local" => Some(Self::Local),
            "deezer" => Some(Self::Deezer),
            "spotify" => Some(Self::Spotify),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// Разобранная ссылка: источник, id и исходный текст без внешних пробелов.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceLink {
    pub kind: SourceKind,
    /// Id трека или альбома.
    pub id: String,
    pub url: String,
}

/// Разбирает ссылку на трек, альбом или локальный файл.
///
/// Пустая строка и мусор дают `SourceKind::Unknown`; локальный путь остаётся
/// локальным, даже если платформа не опознана.
pub fn parse_source_link(text: &str) -> SourceLink {
    let mut result = SourceLink::default();
    let value = text.trim();
    if value.is_empty() {
        return result;
    }
    result.url = value.to_owned();

    // `spotify:` — схема без авторитета: spotify:track:ID и spotify:track/ID.
    if starts_with_ignore_ascii_case(value, "spotify:") {
        result.kind = SourceKind::Spotify;
        // Префикс ASCII, поэтому граница среза гарантированно посимвольная.
        let rest = &value["spotify:".len()..];
        let rest = rest.split(['?', '#']).next().unwrap_or(rest);
        let separator = rest.find([':', '/']);
        let kind = separator
            .map_or(rest, |index| &rest[..index])
            .to_ascii_lowercase();
        if matches!(
            kind.as_str(),
            "track" | "album" | "artist" | "playlist" | "episode" | "show"
        ) {
            if let Some(index) = separator {
                result.id = rest[index + 1..].to_owned();
            }
        }
        return result;
    }

    if let Some((host, path)) = split_web_link(value) {
        match host.as_str() {
            "deezer.com" => {
                result.kind = SourceKind::Deezer;
                result.id = id_from_path(&path, &["track", "album", "playlist"]);
                return result;
            }
            "open.spotify.com" => {
                result.kind = SourceKind::Spotify;
                result.id = id_from_path(
                    &path,
                    &["track", "album", "artist", "playlist", "episode", "show"],
                );
                return result;
            }
            _ => {}
        }
    }

    if looks_like_local_path(value) {
        result.kind = SourceKind::Local;
        result.id = result.url.clone();
    }
    result
}

fn starts_with_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    let text = text.as_bytes();
    let prefix = prefix.as_bytes();
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Разбивает http(s)-подобную ссылку или голый `host/path` на хост и путь.
/// `None`, если авторитет пустой (например, `http:///path`).
fn split_web_link(text: &str) -> Option<(String, String)> {
    let rest = text.trim();
    let rest = match rest.find("://") {
        Some(mark) => &rest[mark + 3..],
        None => rest,
    };
    let cut = rest.find(['/', '?', '#']);
    let authority = cut.map_or(rest, |index| &rest[..index]);
    let path = cut.map_or_else(String::new, |index| rest[index..].to_owned());

    let authority = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let mut host = if let Some(bracketed) = authority.strip_prefix('[') {
        let close = bracketed.find(']')?;
        bracketed[..close].to_ascii_lowercase()
    } else {
        let host = match authority.rfind(':') {
            Some(colon) => &authority[..colon],
            None => authority,
        };
        host.to_ascii_lowercase()
    };
    if host.is_empty() {
        return None;
    }

    // Ведомые поддомены и www не меняют платформу.
    loop {
        if let Some(stripped) = host.strip_prefix("www.") {
            host = stripped.to_owned();
        } else if let Some(stripped) = host.strip_prefix("on.") {
            host = stripped.to_owned();
        } else if let Some(stripped) = host.strip_prefix("m.") {
            host = stripped.to_owned();
        } else {
            break;
        }
    }
    (!host.is_empty()).then_some((host, path))
}

/// Ищет в пути сегмент `track`, `album` и т. п. и возвращает следующий за ним
/// id. Хвост запроса и якорь отрезаются.
fn id_from_path(path: &str, markers: &[&str]) -> String {
    let mut position = 0;
    while position <= path.len() {
        let end = path[position..]
            .find('/')
            .map_or(path.len(), |offset| position + offset);
        let segment = path[position..end].to_ascii_lowercase();
        for marker in markers {
            if segment != *marker || end >= path.len() {
                continue;
            }
            let start = end + 1;
            let id_end = path[start..]
                .find('/')
                .map_or(path.len(), |offset| start + offset);
            let mut id = &path[start..id_end];
            if let Some(cut) = id.find(['?', '#']) {
                id = &id[..cut];
            }
            if !id.is_empty() {
                return id.to_owned();
            }
        }
        if end == path.len() {
            break;
        }
        position = end + 1;
    }
    String::new()
}

fn looks_like_audio_file(value: &str) -> bool {
    const EXTENSIONS: [&str; 7] = [".mp3", ".wav", ".flac", ".m4a", ".ogg", ".aac", ".opus"];
    let lower = value.to_ascii_lowercase();
    EXTENSIONS
        .iter()
        .any(|extension| lower.ends_with(extension))
}

fn looks_like_local_path(value: &str) -> bool {
    if value.contains('\\') {
        return true; // Windows-путь или UNC
    }
    let bytes = value.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if value.starts_with("./") || value.starts_with("../") || value.starts_with('/') {
        return true;
    }
    // Голое имя файла без схемы — тоже локальный трек.
    !value.contains("://") && looks_like_audio_file(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_all_platforms() {
        let link = parse_source_link("https://www.deezer.com/fr/track/3135556?utm_source=x");
        assert_eq!(link.kind, SourceKind::Deezer);
        assert_eq!(link.id, "3135556");

        let link = parse_source_link("deezer.com/album/12345");
        assert_eq!(link.kind, SourceKind::Deezer);
        assert_eq!(link.id, "12345");

        let link =
            parse_source_link("https://open.spotify.com/track/3KkXRkHbMCARz0aVfEt68P?si=abc");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert_eq!(link.id, "3KkXRkHbMCARz0aVfEt68P");

        let link = parse_source_link("open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert_eq!(link.id, "37i9dQZF1DXcBWIGoYBM5M");
    }

    #[test]
    fn parses_spotify_uri_and_rejects_garbage() {
        let link = parse_source_link("spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert_eq!(link.id, "4uLU6hMCjMI75M1A2tKUQC");

        // Схема распознаётся без учёта регистра, разделитель — двоеточие или слэш.
        let link = parse_source_link("SPOTIFY:track/4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert_eq!(link.id, "4uLU6hMCjMI75M1A2tKUQC");

        let link = parse_source_link("spotify:album:1abc");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert_eq!(link.id, "1abc");

        // Неизвестный подтип остаётся Spotify, но без id.
        let link = parse_source_link("spotify:wat:123");
        assert_eq!(link.kind, SourceKind::Spotify);
        assert!(link.id.is_empty());

        assert_eq!(parse_source_link("").kind, SourceKind::Unknown);
        assert_eq!(parse_source_link("   ").kind, SourceKind::Unknown);
        assert_eq!(
            parse_source_link("https://example.com/some/page").kind,
            SourceKind::Unknown
        );
        assert_eq!(parse_source_link("not a link").kind, SourceKind::Unknown);

        let link = parse_source_link("C:\\Music\\track.mp3");
        assert_eq!(link.kind, SourceKind::Local);
        assert_eq!(link.id, "C:\\Music\\track.mp3");
        assert_eq!(parse_source_link("track.mp3").kind, SourceKind::Local);

        assert_eq!(SourceKind::Deezer.name(), "deezer");
        assert_eq!(SourceKind::from_name("deezer"), Some(SourceKind::Deezer));
        assert_eq!(SourceKind::from_name("nope"), None);
    }
}
