//! HLS: разбор плейлиста `.m3u8` и склейка сегментов в один файл.
//!
//! AAC в fMP4, его играет symphonia (`reRust.md` §4.3). Плейлист с ключом
//! `skd://` — DRM: такой трек недоступен, а не «ошибка сети».

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use slmm_net::{HttpClient, HttpError, HttpErrorKind, HttpOptions, resolve_redirect};

use crate::SourceError;

/// Вариант потока из master-плейлиста.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub bandwidth: u64,
    pub url: String,
}

/// Сегменты одного потока. Адреса уже абсолютные.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaPlaylist {
    /// `#EXT-X-MAP`: заголовок fMP4, идёт перед сегментами.
    pub init: Option<String>,
    pub segments: Vec<String>,
    /// Сумма `#EXTINF`.
    pub duration_ms: i64,
}

impl MediaPlaylist {
    /// Расширение склеенного файла: fMP4 — `m4a`, иначе по первому сегменту.
    pub fn extension(&self) -> &'static str {
        if self.init.is_some() {
            return "m4a";
        }
        let first = self
            .segments
            .first()
            .map(String::as_str)
            .unwrap_or_default();
        let path = first.split(['?', '#']).next().unwrap_or_default();
        let extension = path
            .rsplit_once('.')
            .map(|(_, ext)| ext)
            .unwrap_or_default();
        match extension.to_ascii_lowercase().as_str() {
            "mp3" => "mp3",
            "aac" => "aac",
            "ts" => "ts",
            _ => "m4a",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Playlist {
    Master(Vec<Variant>),
    Media(MediaPlaylist),
}

/// Разбор `.m3u8`. `base_url` — адрес самого плейлиста, от него считаются
/// относительные адреса сегментов.
pub fn parse_playlist(base_url: &str, text: &str) -> Result<Playlist, SourceError> {
    let mut lines = text
        .lines()
        .map(|line| line.trim_start_matches('\u{FEFF}').trim())
        .filter(|line| !line.is_empty());
    if lines.next() != Some("#EXTM3U") {
        return Err(SourceError::BadResponse("это не HLS-плейлист".to_owned()));
    }

    let mut variants = Vec::new();
    let mut media = MediaPlaylist::default();
    // Адрес после `#EXT-X-STREAM-INF` — вариант, а не сегмент.
    let mut pending_bandwidth: Option<u64> = None;

    for line in lines {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attribute(attrs, "BANDWIDTH").and_then(|value| value.parse().ok());
            pending_bandwidth = Some(bandwidth.unwrap_or(0));
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-KEY:") {
            check_key(attrs)?;
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-MAP:") {
            let uri = attribute(attrs, "URI")
                .ok_or_else(|| SourceError::BadResponse("#EXT-X-MAP без адреса".to_owned()))?;
            media.init = Some(resolve_redirect(base_url, &uri));
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let seconds: f64 = rest
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .parse()
                .unwrap_or(0.0);
            media.duration_ms += (seconds * 1000.0).round() as i64;
        } else if line.starts_with('#') {
            // Остальные теги склейке не нужны.
        } else if let Some(bandwidth) = pending_bandwidth.take() {
            variants.push(Variant {
                bandwidth,
                url: resolve_redirect(base_url, line),
            });
        } else {
            media.segments.push(resolve_redirect(base_url, line));
        }
    }

    if !variants.is_empty() {
        return Ok(Playlist::Master(variants));
    }
    if media.segments.is_empty() {
        return Err(SourceError::BadResponse(
            "в плейлисте нет сегментов".to_owned(),
        ));
    }
    Ok(Playlist::Media(media))
}

/// Шифрование: `NONE` — можно качать; `skd://` и `SAMPLE-AES` — DRM;
/// `AES-128` пока не расшифровываем. Всё кроме `NONE` — «недоступен».
fn check_key(attrs: &str) -> Result<(), SourceError> {
    let method = attribute(attrs, "METHOD").unwrap_or_default();
    if method.eq_ignore_ascii_case("NONE") {
        return Ok(());
    }
    let uri = attribute(attrs, "URI").unwrap_or_default();
    if uri.starts_with("skd://") || method.starts_with("SAMPLE-AES") {
        return Err(SourceError::Unavailable("трек защищён DRM".to_owned()));
    }
    Err(SourceError::Unavailable(format!(
        "шифрование HLS {method} не поддерживается"
    )))
}

/// Значение атрибута `NAME=value` из списка через запятую. Запятые внутри
/// кавычек (`CODECS="mp4a.40.2,avc1"`) список не режут.
fn attribute(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    while !rest.is_empty() {
        let (key, after_key) = rest.split_once('=')?;
        let (value, after_value) = match after_key.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find('"')?;
                (&quoted[..end], &quoted[end + 1..])
            }
            None => after_key.split_once(',').unwrap_or((after_key, "")),
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(value.trim().to_owned());
        }
        rest = after_value.trim_start_matches([',', ' ']);
    }
    None
}

/// Качает плейлист; из master берёт вариант с наибольшим `BANDWIDTH`.
pub fn fetch_media_playlist(
    client: &mut HttpClient<'_>,
    url: &str,
) -> Result<MediaPlaylist, SourceError> {
    let text = client.get(url, HttpOptions::default())?.body;
    let variants = match parse_playlist(url, &text)? {
        Playlist::Media(media) => return Ok(media),
        Playlist::Master(variants) => variants,
    };
    let best = variants
        .into_iter()
        .max_by_key(|variant| variant.bandwidth)
        .ok_or_else(|| SourceError::BadResponse("пустой master-плейлист".to_owned()))?;
    let text = client.get(&best.url, HttpOptions::default())?.body;
    match parse_playlist(&best.url, &text)? {
        Playlist::Media(media) => Ok(media),
        Playlist::Master(_) => Err(SourceError::BadResponse(
            "master-плейлист ссылается на master".to_owned(),
        )),
    }
}

/// Скачивает `init` и сегменты по порядку и склеивает их в `target`.
/// Пишет во временный `<target>.part` и переименовывает только в конце: целый
/// файл нельзя спутать с недокачанным. `progress(готово, всего)` — в сегментах.
pub fn download_segments(
    client: &mut HttpClient<'_>,
    playlist: &MediaPlaylist,
    target: &Path,
    cancelled: Option<Arc<AtomicBool>>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(), SourceError> {
    let part = with_suffix(target, ".part");
    let segment = with_suffix(target, ".seg");
    let result =
        write_segments(client, playlist, &part, &segment, cancelled, progress).and_then(|()| {
            // На Windows `rename` не заменяет существующий файл.
            if target.exists() {
                fs::remove_file(target)?;
            }
            fs::rename(&part, target).map_err(SourceError::from)
        });
    let _ = fs::remove_file(&segment);
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn write_segments(
    client: &mut HttpClient<'_>,
    playlist: &MediaPlaylist,
    part: &Path,
    segment: &Path,
    cancelled: Option<Arc<AtomicBool>>,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(), SourceError> {
    let urls: Vec<&String> = playlist.init.iter().chain(&playlist.segments).collect();
    let mut out = BufWriter::new(File::create(part)?);
    for (index, url) in urls.iter().enumerate() {
        if cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(cancel_error());
        }
        let flag = cancelled.clone();
        let options = HttpOptions {
            cancelled: flag.map(|flag| {
                Box::new(move || flag.load(Ordering::Relaxed)) as Box<dyn Fn() -> bool>
            }),
            ..HttpOptions::default()
        };
        client.download(url, segment, options)?;
        io::copy(&mut File::open(segment)?, &mut out)?;
        progress(index + 1, urls.len());
    }
    out.into_inner()
        .map_err(io::IntoInnerError::into_error)?
        .sync_all()?;
    Ok(())
}

fn cancel_error() -> SourceError {
    SourceError::Network(HttpError {
        kind: HttpErrorKind::Cancelled,
        message: HttpErrorKind::Cancelled.message(0),
        status: 0,
        retry_after_ms: None,
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockTransport, client};

    const BASE: &str = "https://cdn.test/media/track/playlist.m3u8";

    #[test]
    fn parses_fmp4_media_playlist() {
        let text = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n\
                    #EXTINF:9.98,\nseg0.m4s?t=1\n#EXTINF:5.5,\n/abs/seg1.m4s\n#EXT-X-ENDLIST\n";
        let Playlist::Media(media) = parse_playlist(BASE, text).expect("плейлист читается")
        else {
            panic!("ожидался media-плейлист");
        };
        assert_eq!(
            media.init.as_deref(),
            Some("https://cdn.test/media/track/init.mp4")
        );
        assert_eq!(
            media.segments,
            vec![
                "https://cdn.test/media/track/seg0.m4s?t=1".to_owned(),
                "https://cdn.test/abs/seg1.m4s".to_owned(),
            ]
        );
        assert_eq!(media.duration_ms, 15_480);
        assert_eq!(media.extension(), "m4a");
    }

    #[test]
    fn picks_extension_from_segments_without_map() {
        let text = "#EXTM3U\n#EXTINF:10,\nhttps://cf.test/a.mp3?sig=x\n";
        let Playlist::Media(media) = parse_playlist(BASE, text).expect("плейлист читается")
        else {
            panic!("ожидался media-плейлист");
        };
        assert_eq!(media.extension(), "mp3");
    }

    #[test]
    fn master_lists_variants_with_quoted_commas() {
        let text = "#EXTM3U\n\
                    #EXT-X-STREAM-INF:CODECS=\"mp4a.40.2,avc1\",BANDWIDTH=64000\nlow.m3u8\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=160000\nhigh.m3u8\n";
        assert_eq!(
            parse_playlist(BASE, text).expect("плейлист читается"),
            Playlist::Master(vec![
                Variant {
                    bandwidth: 64_000,
                    url: "https://cdn.test/media/track/low.m3u8".to_owned(),
                },
                Variant {
                    bandwidth: 160_000,
                    url: "https://cdn.test/media/track/high.m3u8".to_owned(),
                },
            ])
        );
    }

    #[test]
    fn drm_and_encryption_mean_unavailable() {
        let drm =
            "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"skd://key\"\n#EXTINF:1,\na.m4s\n";
        let aes = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://k.test/k\"\n#EXTINF:1,\na.ts\n";
        let none = "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:1,\na.ts\n";
        for text in [drm, aes] {
            assert!(matches!(
                parse_playlist(BASE, text),
                Err(SourceError::Unavailable(_))
            ));
        }
        assert!(parse_playlist(BASE, none).is_ok());
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            parse_playlist(BASE, "<html>"),
            Err(SourceError::BadResponse(_))
        ));
        assert!(matches!(
            parse_playlist(BASE, "#EXTM3U\n#EXT-X-ENDLIST\n"),
            Err(SourceError::BadResponse(_))
        ));
    }

    #[test]
    fn downloads_best_variant_and_joins_segments() {
        let mut transport = MockTransport::default()
            .route(
                "https://cdn.test/master.m3u8",
                200,
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=9\nhigh.m3u8\n",
            )
            .route(
                "https://cdn.test/high.m3u8",
                200,
                "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:1,\ns0.m4s\n#EXTINF:1,\ns1.m4s\n",
            )
            .route("https://cdn.test/init.mp4", 200, "INIT")
            .route("https://cdn.test/s0.m4s", 200, "-zero")
            .route("https://cdn.test/s1.m4s", 200, "-one");
        let dir = temp_dir("join");
        let target = dir.join("track.m4a");
        let mut steps = Vec::new();
        {
            let mut client = client(&mut transport);
            let media = fetch_media_playlist(&mut client, "https://cdn.test/master.m3u8")
                .expect("плейлист скачан");
            download_segments(&mut client, &media, &target, None, &mut |done, total| {
                steps.push((done, total));
            })
            .expect("сегменты скачаны");
        }
        assert_eq!(fs::read(&target).expect("файл есть"), b"INIT-zero-one");
        assert_eq!(steps, vec![(1, 3), (2, 3), (3, 3)]);
        assert!(!transport.requests.iter().any(|url| url.contains("low")));
        assert!(!with_suffix(&target, ".part").exists());
        assert!(!with_suffix(&target, ".seg").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_segment_leaves_no_files() {
        let mut transport = MockTransport::default()
            .route("https://cdn.test/s0.m4s", 200, "ok")
            .route("https://cdn.test/s1.m4s", 500, "");
        let media = MediaPlaylist {
            init: None,
            segments: vec![
                "https://cdn.test/s0.m4s".to_owned(),
                "https://cdn.test/s1.m4s".to_owned(),
            ],
            duration_ms: 0,
        };
        let dir = temp_dir("fail");
        let target = dir.join("track.m4a");
        let result = download_segments(
            &mut client(&mut transport),
            &media,
            &target,
            None,
            &mut |_, _| {},
        );
        assert!(matches!(result, Err(SourceError::Network(_))));
        assert!(!target.exists());
        assert!(!with_suffix(&target, ".part").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_stops_before_next_segment() {
        let mut transport = MockTransport::default().route("https://cdn.test/", 200, "x");
        let media = MediaPlaylist {
            segments: vec!["https://cdn.test/a.ts".to_owned()],
            ..MediaPlaylist::default()
        };
        let dir = temp_dir("cancel");
        let target = dir.join("track.ts");
        let flag = Arc::new(AtomicBool::new(true));
        let result = download_segments(
            &mut client(&mut transport),
            &media,
            &target,
            Some(flag),
            &mut |_, _| {},
        );
        assert!(matches!(
            result,
            Err(SourceError::Network(ref error)) if error.kind == HttpErrorKind::Cancelled
        ));
        assert!(transport.requests.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("slmm-hls-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("временная папка");
        dir
    }
}
