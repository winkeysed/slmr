//! Файлы и пути приложения. `slmm-ui` файлов не касается (`codeRM.md` §14),
//! поэтому всё чтение и запись живут здесь.
//!
//! Порт `platform/win_files.*` и файловых помощников `main.cpp`. Пути в
//! настройках и очереди — строки UTF-8, как в C++-версии.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use slmm_core::{has_audio_extension, sort_tracks_by_file_name};

/// Папка программы: рядом лежат `assets`, арт и настройки по умолчанию.
pub fn executable_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Папка профиля: журнал, кэш и старые настройки (`%APPDATA%\SlMM`).
#[cfg(windows)]
pub fn app_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(|value| PathBuf::from(value).join("SlMM"))
}

/// Вне Windows — `$XDG_CONFIG_HOME/slmm`, иначе `~/.config/slmm`.
#[cfg(not(windows))]
pub fn app_data_dir() -> Option<PathBuf> {
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(config).join("slmm"));
    }
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| PathBuf::from(home).join(".config").join("slmm"))
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Абсолютный путь строкой. Не удалось — путь как есть.
pub fn absolute_text(path: &Path) -> String {
    path_text(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// Относительные пути из настроек считаются от папки программы. Пусто — `None`.
pub fn resolve_configured(base: &Path, value: &str) -> Option<PathBuf> {
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    Some(if path.is_relative() {
        base.join(path)
    } else {
        path
    })
}

/// Один ли это файл. Windows не различает регистр и разделители, остальные
/// системы сравнивают как есть. Пустой путь ни с чем не совпадает.
pub fn same_path(left: &str, right: &str) -> bool {
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if cfg!(windows) {
        let fold = |text: &str| text.replace('/', "\\").to_lowercase();
        fold(left) == fold(right)
    } else {
        left == right
    }
}

pub fn file_exists(path: &Path) -> bool {
    path.is_file()
}

/// Текст файла. BOM UTF-8 срезается, битые байты заменяются: LRC из
/// интернета и руками правленный `config.json` бывают любыми.
pub fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}

/// Атомарная запись: временный файл рядом, `sync`, затем `rename` поверх.
/// Обрыв посередине оставляет старый файл целым (`codeRM.md` §14).
pub fn write_file_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "путь без имени файла"))?
        .to_os_string();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        // На Windows `rename` заменяет существующий файл (MOVEFILE_REPLACE_EXISTING).
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Треки папки: только аудио, абсолютные пути, по имени файла. Нет папки —
/// пустой список.
pub fn scan_music(directory: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut tracks: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| absolute_text(&entry.path()))
        .filter(|path| has_audio_extension(path))
        .collect();
    sort_tracks_by_file_name(&mut tracks);
    tracks
}

/// Текст к треку: явно заданный файл важнее всего, затем `assets/synced` с
/// тем же именем (`.lrc`, потом `.txt`), затем LRC рядом с треком.
pub fn lyrics_for_track(
    audio: Option<&Path>,
    configured: Option<&Path>,
    synced: &Path,
) -> Option<PathBuf> {
    if let Some(configured) = configured {
        return Some(configured.to_path_buf());
    }
    let audio = audio?;
    let name = audio.file_name()?;
    for extension in ["lrc", "txt"] {
        let candidate = synced.join(name).with_extension(extension);
        if file_exists(&candidate) {
            return Some(candidate);
        }
    }
    let beside = audio.with_extension("lrc");
    file_exists(&beside).then_some(beside)
}

/// Куда писать отредактированные таймкоды: рядом с треком, чтобы не затирать
/// исходный LRC из `assets`; в демо-режиме — `<текст>-edited.lrc` рядом с
/// загруженным текстом.
pub fn lyrics_save_path(audio: Option<&Path>, lyrics: Option<&Path>) -> Option<PathBuf> {
    if let Some(audio) = audio {
        return Some(audio.with_extension("lrc"));
    }
    let lyrics = lyrics?;
    let stem = lyrics.file_stem()?.to_string_lossy().into_owned();
    Some(lyrics.with_file_name(format!("{stem}-edited.lrc")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("slmr-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn empty_paths_never_match() {
        assert!(!same_path("", ""));
        assert!(!same_path("a.mp3", ""));
        assert!(same_path("a.mp3", "a.mp3"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_ignore_case_and_separators() {
        assert!(same_path(r"C:\Music\A.mp3", "c:/music/a.MP3"));
    }

    #[test]
    fn configured_paths_are_relative_to_the_program() {
        let base = Path::new("base");
        assert_eq!(resolve_configured(base, ""), None);
        assert_eq!(
            resolve_configured(base, "assets/art.txt"),
            Some(base.join("assets/art.txt"))
        );
    }

    #[test]
    fn edited_lyrics_go_beside_the_track_or_the_text() {
        assert_eq!(
            lyrics_save_path(Some(Path::new("m/song.mp3")), Some(Path::new("s/song.lrc"))),
            Some(PathBuf::from("m/song.lrc"))
        );
        assert_eq!(
            lyrics_save_path(None, Some(Path::new("s/song.lrc"))),
            Some(PathBuf::from("s/song-edited.lrc"))
        );
        assert_eq!(lyrics_save_path(None, None), None);
    }

    #[test]
    fn lyrics_prefer_configured_then_synced_then_beside() {
        let dir = temp_dir("lyrics");
        let synced = dir.join("synced");
        fs::create_dir_all(&synced).unwrap();
        let audio = dir.join("song.mp3");
        assert_eq!(lyrics_for_track(Some(&audio), None, &synced), None);

        fs::write(dir.join("song.lrc"), "[00:01]a").unwrap();
        assert_eq!(
            lyrics_for_track(Some(&audio), None, &synced),
            Some(dir.join("song.lrc"))
        );

        fs::write(synced.join("song.txt"), "[00:01]b").unwrap();
        assert_eq!(
            lyrics_for_track(Some(&audio), None, &synced),
            Some(synced.join("song.txt"))
        );

        let configured = dir.join("fixed.lrc");
        assert_eq!(
            lyrics_for_track(Some(&audio), Some(&configured), &synced),
            Some(configured.clone())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let dir = temp_dir("atomic");
        let path = dir.join("nested").join("config.json");
        write_file_atomic(&path, "one").unwrap();
        write_file_atomic(&path, "two").unwrap();
        assert_eq!(read_text(&path).as_deref(), Some("two"));
        assert!(!dir.join("nested").join("config.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_keeps_only_audio_sorted() {
        let dir = temp_dir("scan");
        for name in ["b.mp3", "a.wav", "notes.txt"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let names: Vec<String> = scan_music(&dir)
            .iter()
            .map(|path| {
                Path::new(path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["a.wav", "b.mp3"]);
        assert!(scan_music(&dir.join("missing")).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bom_is_stripped() {
        let dir = temp_dir("bom");
        let path = dir.join("a.lrc");
        fs::write(&path, "\u{feff}[00:01]x").unwrap();
        assert_eq!(read_text(&path).as_deref(), Some("[00:01]x"));
        let _ = fs::remove_dir_all(&dir);
    }
}
