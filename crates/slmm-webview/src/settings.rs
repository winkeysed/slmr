//! Настройки web-плеера. Хранятся в JSON рядом с библиотекой и проверяются
//! при загрузке и каждом изменении: фронтенд только отображает эффективное
//! состояние, пришедшее из Rust.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const PALETTES: &[&str] = &["mono", "paper", "mint", "sunset", "cover"];
pub const FONTS: &[&str] = &[
    "medeo",
    "inter",
    "onest",
    "unbounded",
    "golos",
    "playfair",
    "caveat",
    "jetbrains",
    "pixel",
];
pub const LYRIC_SIZES: &[&str] = &["small", "normal", "large"];
pub const REPEAT_MODES: &[&str] = &["off", "all", "one"];
pub const VISUALIZER_MODES: &[&str] = &["bars", "wave", "off"];
pub const SPEED_NORMAL: f32 = 1.0;
pub const SPEED_UP: f32 = 1.25;
pub const SPEED_SLOW: f32 = 0.8;
pub const LYRIC_OFFSET_LIMIT_MS: i64 = 60_000;
const SETTINGS_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FxSettings {
    pub reverb: bool,
    pub reverb_mix: f32,
    pub bass: bool,
    pub bass_gain: f32,
    pub lofi: bool,
    pub pan8d: bool,
}

impl Default for FxSettings {
    fn default() -> Self {
        Self {
            reverb: false,
            reverb_mix: 0.25,
            bass: false,
            bass_gain: 6.0,
            lofi: false,
            pan8d: false,
        }
    }
}

impl FxSettings {
    pub fn sanitize(&mut self) {
        self.reverb_mix = if self.reverb_mix.is_finite() {
            self.reverb_mix.clamp(0.1, 0.8)
        } else {
            0.25
        };
        self.bass_gain = if self.bass_gain.is_finite() {
            self.bass_gain.clamp(2.0, 12.0)
        } else {
            6.0
        };
    }

    pub fn active_count(&self) -> usize {
        usize::from(self.reverb) + usize::from(self.bass) + usize::from(self.lofi) + usize::from(self.pan8d)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackTransition {
    #[default]
    VolumeVar,
    SpeedVar,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(default)]
    pub version: u32,
    pub palette: String,
    pub font: String,
    pub lyric_size: String,
    pub animations: bool,
    pub playback_transition: PlaybackTransition,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: String,
    pub speed: f32,
    pub offsets: BTreeMap<String, i64>,
    pub visualizer_mode: String,
    pub fx: FxSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            palette: "mono".to_owned(),
            font: "medeo".to_owned(),
            lyric_size: "normal".to_owned(),
            animations: true,
            playback_transition: PlaybackTransition::default(),
            volume: 0.8,
            shuffle: false,
            repeat: "off".to_owned(),
            speed: SPEED_NORMAL,
            offsets: BTreeMap::new(),
            visualizer_mode: "bars".to_owned(),
            fx: FxSettings::default(),
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        self.version = SETTINGS_VERSION;
        if !PALETTES.contains(&self.palette.as_str()) {
            self.palette = "mono".to_owned();
        }
        if !FONTS.contains(&self.font.as_str()) {
            self.font = "medeo".to_owned();
        }
        if !LYRIC_SIZES.contains(&self.lyric_size.as_str()) {
            self.lyric_size = "normal".to_owned();
        }
        if !REPEAT_MODES.contains(&self.repeat.as_str()) {
            self.repeat = "off".to_owned();
        }
        if !VISUALIZER_MODES.contains(&self.visualizer_mode.as_str()) {
            self.visualizer_mode = "bars".to_owned();
        }
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            0.8
        };
        self.speed = if (self.speed - SPEED_UP).abs() < 0.001 {
            SPEED_UP
        } else if (self.speed - SPEED_SLOW).abs() < 0.001 {
            SPEED_SLOW
        } else {
            SPEED_NORMAL
        };
        self.fx.sanitize();
        self.offsets.retain(|key, value| {
            if key.trim().is_empty() {
                return false;
            }
            *value = (*value).clamp(-LYRIC_OFFSET_LIMIT_MS, LYRIC_OFFSET_LIMIT_MS);
            true
        });
    }

    pub fn offset_for(&self, key: &str) -> i64 {
        self.offsets
            .get(key)
            .copied()
            .unwrap_or(0)
            .clamp(-LYRIC_OFFSET_LIMIT_MS, LYRIC_OFFSET_LIMIT_MS)
    }

    pub fn apply_patch(&mut self, patch: SettingsPatch) -> Option<bool> {
        if let Some(value) = patch.palette {
            self.palette = value;
        }
        if let Some(value) = patch.font {
            self.font = value;
        }
        if let Some(value) = patch.lyric_size {
            self.lyric_size = value;
        }
        if let Some(value) = patch.animations {
            self.animations = value;
        }
        if let Some(value) = patch.playback_transition {
            self.playback_transition = value;
        }
        if let Some(value) = patch.volume {
            self.volume = value;
        }
        if let Some(value) = patch.shuffle {
            self.shuffle = value;
        }
        if let Some(value) = patch.repeat {
            self.repeat = value;
        }
        if let Some(value) = patch.speed {
            self.speed = value;
        }
        if let Some(value) = patch.offsets {
            self.offsets = value;
        }
        if let Some(value) = patch.visualizer_mode {
            self.visualizer_mode = value;
        }
        if let Some(fx) = patch.fx {
            if let Some(value) = fx.reverb {
                self.fx.reverb = value;
            }
            if let Some(value) = fx.reverb_mix {
                self.fx.reverb_mix = value;
            }
            if let Some(value) = fx.bass {
                self.fx.bass = value;
            }
            if let Some(value) = fx.bass_gain {
                self.fx.bass_gain = value;
            }
            if let Some(value) = fx.lofi {
                self.fx.lofi = value;
            }
            if let Some(value) = fx.pan8d {
                self.fx.pan8d = value;
            }
        }
        self.sanitize();
        patch.muted
    }

    pub fn toggle_fx(&mut self, key: &str) -> Result<bool, String> {
        match key {
            "reverb" => self.fx.reverb = !self.fx.reverb,
            "bass" => self.fx.bass = !self.fx.bass,
            "lofi" => self.fx.lofi = !self.fx.lofi,
            "pan8d" => self.fx.pan8d = !self.fx.pan8d,
            _ => return Err(format!("Unknown audio effect: {key}")),
        }
        Ok(matches!(key, "reverb" if self.fx.reverb)
            || matches!(key, "bass" if self.fx.bass)
            || matches!(key, "lofi" if self.fx.lofi)
            || matches!(key, "pan8d" if self.fx.pan8d))
    }

    pub fn reset_fx(&mut self) {
        self.fx.reverb = false;
        self.fx.bass = false;
        self.fx.lofi = false;
        self.fx.pan8d = false;
    }

    pub fn slowed_reverb_active(&self) -> bool {
        (self.speed - SPEED_SLOW).abs() < 0.001 && self.fx.reverb
    }

    pub fn toggle_slowed_reverb(&mut self) {
        let active = self.slowed_reverb_active();
        self.fx.reverb = !active;
        self.speed = if active { SPEED_NORMAL } else { SPEED_SLOW };
        self.sanitize();
    }

    pub fn cycle_repeat(&mut self) {
        let index = REPEAT_MODES
            .iter()
            .position(|mode| *mode == self.repeat)
            .unwrap_or(0);
        self.repeat = REPEAT_MODES[(index + 1) % REPEAT_MODES.len()].to_owned();
    }

    pub fn adjust_offset(&mut self, key: &str, delta_ms: i64) -> i64 {
        if key.trim().is_empty() {
            return 0;
        }
        let next = self
            .offset_for(key)
            .saturating_add(delta_ms)
            .clamp(-LYRIC_OFFSET_LIMIT_MS, LYRIC_OFFSET_LIMIT_MS);
        if next == 0 {
            self.offsets.remove(key);
        } else {
            self.offsets.insert(key.to_owned(), next);
        }
        next
    }

    pub fn reset_offset(&mut self, key: &str) -> i64 {
        self.offsets.remove(key);
        0
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FxPatch {
    pub reverb: Option<bool>,
    pub reverb_mix: Option<f32>,
    pub bass: Option<bool>,
    pub bass_gain: Option<f32>,
    pub lofi: Option<bool>,
    pub pan8d: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPatch {
    pub palette: Option<String>,
    pub font: Option<String>,
    pub lyric_size: Option<String>,
    pub animations: Option<bool>,
    pub playback_transition: Option<PlaybackTransition>,
    pub volume: Option<f32>,
    pub shuffle: Option<bool>,
    pub repeat: Option<String>,
    pub speed: Option<f32>,
    pub offsets: Option<BTreeMap<String, i64>>,
    pub visualizer_mode: Option<String>,
    pub fx: Option<FxPatch>,
    /// Громкость выключена только на время сеанса и не записывается на диск.
    pub muted: Option<bool>,
}

pub struct SettingsStore {
    path: PathBuf,
    settings: Settings,
}

impl SettingsStore {
    pub fn managed() -> Self {
        let path = default_settings_path().unwrap_or_else(|_| PathBuf::from("slmr-web-settings.json"));
        Self::load(path)
    }

    pub fn load(path: PathBuf) -> Self {
        let settings = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .map(|mut settings| {
                settings.sanitize();
                settings
            })
            .unwrap_or_default();
        Self { path, settings }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut text = serde_json::to_string_pretty(&self.settings)?;
        text.push('\n');
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, text.as_bytes())?;
        match fs::rename(&temporary, &self.path) {
            Ok(()) => Ok(()),
            Err(_) => {
                if self.path.exists() {
                    let _ = fs::remove_file(&self.path);
                }
                fs::rename(&temporary, &self.path).or_else(|_| {
                    let _ = fs::remove_file(&temporary);
                    fs::write(&self.path, text.as_bytes())
                })
            }
        }
    }
}

pub fn default_settings_path() -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let data_root = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("APPDATA is not available"))?;

    #[cfg(not(target_os = "windows"))]
    let data_root = if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(path)
    } else {
        PathBuf::from(
            std::env::var_os("HOME")
                .ok_or_else(|| io::Error::other("Neither XDG_DATA_HOME nor HOME is available"))?,
        )
        .join(".local")
        .join("share")
    };

    Ok(data_root.join("slmr").join("web-settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    fn temp_file(name: &str) -> PathBuf {
        let sequence = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "slmr-settings-{name}-{}-{sequence}.json",
            std::process::id()
        ))
    }

    #[test]
    fn default_values_match_the_frontend_contract() {
        let settings = Settings::default();
        assert_eq!(settings.palette, "mono");
        assert_eq!(settings.font, "medeo");
        assert_eq!(settings.lyric_size, "normal");
        assert!(settings.animations);
        assert!((settings.volume - 0.8).abs() < f32::EPSILON);
        assert_eq!(settings.repeat, "off");
        assert!((settings.speed - 1.0).abs() < f32::EPSILON);
        assert_eq!(settings.visualizer_mode, "bars");
        assert_eq!(settings.fx, FxSettings::default());
    }

    #[test]
    fn load_sanitizes_invalid_values_and_clamps_fx() {
        let path = temp_file("sanitize");
        let invalid = serde_json::json!({
            "palette": "unknown",
            "font": "unknown",
            "lyricSize": "huge",
            "volume": 4.0,
            "repeat": "forever",
            "speed": 2.0,
            "visualizerMode": "plasma",
            "offsets": { "song": 900000 },
            "fx": { "reverbMix": 0.95, "bassGain": 0.5 }
        });
        fs::write(&path, invalid.to_string()).unwrap();
        let store = SettingsStore::load(path.clone());
        let settings = store.settings();
        assert_eq!(settings.palette, "mono");
        assert_eq!(settings.font, "medeo");
        assert_eq!(settings.lyric_size, "normal");
        assert_eq!(settings.volume, 1.0);
        assert_eq!(settings.repeat, "off");
        assert_eq!(settings.speed, 1.0);
        assert_eq!(settings.visualizer_mode, "bars");
        assert_eq!(settings.offsets.get("song"), Some(&60_000));
        assert_eq!(settings.fx.reverb_mix, 0.8);
        assert_eq!(settings.fx.bass_gain, 2.0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn patch_persists_and_reloads() {
        let path = temp_file("persist");
        let mut store = SettingsStore::load(path.clone());
        *store.settings_mut() = Settings::default();
        let muted = store.settings_mut().apply_patch(SettingsPatch {
            palette: Some("mint".to_owned()),
            volume: Some(0.35),
            playback_transition: Some(PlaybackTransition::SpeedVar),
            visualizer_mode: Some("wave".to_owned()),
            fx: Some(FxPatch {
                reverb: Some(true),
                reverb_mix: Some(0.55),
                ..FxPatch::default()
            }),
            muted: Some(true),
            ..SettingsPatch::default()
        });
        assert_eq!(muted, Some(true));
        store.save().unwrap();
        let reloaded = SettingsStore::load(path.clone());
        assert_eq!(reloaded.settings().palette, "mint");
        assert!((reloaded.settings().volume - 0.35).abs() < 1e-4);
        assert_eq!(reloaded.settings().visualizer_mode, "wave");
        assert_eq!(reloaded.settings().playback_transition, PlaybackTransition::SpeedVar);
        assert!(reloaded.settings().fx.reverb);
        assert!((reloaded.settings().fx.reverb_mix - 0.55).abs() < 1e-4);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("muted"), "session mute must not be persisted");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn fx_preset_and_offsets_follow_existing_behavior() {
        let mut settings = Settings::default();
        settings.toggle_slowed_reverb();
        assert!(settings.fx.reverb);
        assert!((settings.speed - 0.8).abs() < f32::EPSILON);
        assert!(settings.slowed_reverb_active());
        settings.reset_fx();
        assert!(!settings.fx.reverb);
        assert!((settings.speed - 0.8).abs() < f32::EPSILON);
        assert_eq!(settings.adjust_offset("song", 150), 150);
        assert_eq!(settings.adjust_offset("song", 100_000), 60_000);
        assert_eq!(settings.adjust_offset("song", -100_000), -40_000);
        assert_eq!(settings.reset_offset("song"), 0);
        assert_eq!(settings.offset_for("song"), 0);
        settings.cycle_repeat();
        assert_eq!(settings.repeat, "all");
        settings.cycle_repeat();
        assert_eq!(settings.repeat, "one");
        settings.cycle_repeat();
        assert_eq!(settings.repeat, "off");
    }
}
