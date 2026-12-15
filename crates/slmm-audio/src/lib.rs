//! `slmm-audio` — плеер с фейдами поверх `rodio`. Порт `src/audio/mci_player.*`:
//! MCI заменён на `rodio`, логика громкости, паузы и повтора перенесена как есть.
//! `mf_transcode` и `core/mp3.h` не нужны: AAC играет напрямую, длительность
//! даёт декодер.
//!
//! Плеер живёт в главном потоке: часы общие через `Rc`.

#![forbid(unsafe_code)]

pub mod backend;
pub mod error;
pub mod player;

pub use backend::{Backend, RodioBackend};
pub use error::AudioError;
pub use player::{FadeOptions, PlaybackMode, Player};
