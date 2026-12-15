//! `slmm-net`. Источники не знают про интерфейс: они отдают данные и события.
//! Сеть только через [`slmm_net::HttpClient`], поэтому все тесты идут на
//! подставном транспорте без интернета.
//!
//! Порт `src/source/*` — `reRust.md` §5.4.

#![forbid(unsafe_code)]

pub mod error;
pub mod hls;
pub mod lrclib;

#[cfg(test)]
mod mock;

pub use error::SourceError;
pub use hls::{
    MediaPlaylist, Playlist, Variant, download_segments, fetch_media_playlist, parse_playlist,
};
pub use lrclib::{FoundLyrics, LrcLib, LyricsQuery};
