use serde::{Deserialize, Serialize};
use slmm_net::{HttpClient, HttpSettings, ReqwestTransport};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::UNIX_EPOCH,
};
use tauri::WebviewWindow;

use crate::covers::{self, CoverQuery};

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac"];
const LYRIC_EXTENSIONS: &[&str] = &["lrc", "txt"];
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
const SYNCED_DIRECTORY: &str = "synced";
const GENERIC_COVER_STEMS: &[&str] = &["cover", "folder", "front"];
const MAX_FILENAME_PART_CHARS: usize = 120;
const COMPARISON_BUFFER_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub last_modified: u64,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySnapshot {
    pub root: String,
    pub files: Vec<LibraryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCandidate {
    pub source_path: String,
    pub file_name: String,
    pub title: String,
    pub artist: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTrackInput {
    pub source_path: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
}

/// Помнит обложки, выбранные пользователем вручную, чтобы автоматическая
/// загрузка, завершившаяся позже, не перезаписала их на диске.
#[derive(Clone, Default)]
pub struct CoverState {
    user_chosen: Arc<Mutex<HashSet<String>>>,
}

impl CoverState {
    fn lock(&self) -> io::Result<MutexGuard<'_, HashSet<String>>> {
        self.user_chosen
            .lock()
            .map_err(|_| io::Error::other("Cover state is unavailable"))
    }

    pub(crate) fn is_user_chosen(&self, track_path: &str) -> io::Result<bool> {
        Ok(self.lock()?.contains(track_path))
    }

    pub(crate) fn attach_user_cover(
        &self,
        library: &Library,
        source_path: &str,
        track_path: &str,
    ) -> io::Result<LibraryEntry> {
        let mut chosen = self.lock()?;
        let entry = library.attach_cover(source_path, track_path)?;
        chosen.insert(track_path.to_owned());
        Ok(entry)
    }

    pub(crate) fn write_fetched_cover(
        &self,
        library: &Library,
        track_path: &str,
        bytes: &[u8],
        extension: &str,
    ) -> io::Result<LibraryEntry> {
        let chosen = self.lock()?;
        if chosen.contains(track_path) {
            return Err(invalid_input(
                "The track already has a manually chosen cover",
            ));
        }
        library.write_cover_bytes(track_path, bytes, extension)
    }
}

#[derive(Clone)]
pub(crate) struct Library {
    root: PathBuf,
}

impl Library {
    pub(crate) fn managed() -> io::Result<Self> {
        Ok(Self::at(default_library_root()?))
    }

    pub(crate) fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn create(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)
    }

    /// Возвращает список аудиофайлов из выбранных файлов и папок с
    /// предварительно разобранными названием и исполнителем.
    pub(crate) fn inspect(&self, paths: Vec<String>) -> io::Result<Vec<ImportCandidate>> {
        let mut files = Vec::new();
        for selected in paths {
            let source = PathBuf::from(selected);
            let metadata = fs::metadata(&source)?;
            if metadata.is_dir() {
                let mut directory_files = Vec::new();
                collect_supported_files(&source, &mut directory_files)?;
                directory_files.sort();
                files.extend(
                    directory_files
                        .into_iter()
                        .filter(|path| kind_for_path(path) == Some("audio")),
                );
            } else if metadata.is_file() && kind_for_path(&source) == Some("audio") {
                files.push(source);
            }
        }

        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for file in files {
            let identity = file.canonicalize().unwrap_or_else(|_| file.clone());
            if !seen.insert(identity) {
                continue;
            }
            let file_name = file
                .file_name()
                .ok_or_else(|| invalid_input("Imported audio file has no filename"))?
                .to_string_lossy()
                .into_owned();
            let (title, artist) = track_info_from_file_name(&file_name);
            candidates.push(ImportCandidate {
                source_path: file.to_string_lossy().into_owned(),
                file_name,
                title,
                artist,
            });
        }
        Ok(candidates)
    }

    pub(crate) fn snapshot(&self) -> io::Result<LibrarySnapshot> {
        self.create()?;
        self.migrate_legacy_layout()?;
        let mut paths = Vec::new();
        collect_supported_files(&self.root, &mut paths)?;
        paths.sort();
        let mut files = paths
            .iter()
            .map(|path| entry_from_path(&self.root, path))
            .collect::<io::Result<Vec<_>>>()?;
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(LibrarySnapshot {
            root: self.root.to_string_lossy().into_owned(),
            files,
        })
    }

    pub(crate) fn import(&self, tracks: Vec<ImportTrackInput>) -> io::Result<LibrarySnapshot> {
        self.create()?;
        self.migrate_legacy_layout()?;
        for track in tracks {
            let source = PathBuf::from(&track.source_path);
            let metadata = fs::metadata(&source)?;
            if !metadata.is_file() || kind_for_path(&source) != Some("audio") {
                return Err(invalid_input(format!(
                    "Not an audio file: {}",
                    track.source_path
                )));
            }
            let entry = self.import_track(&source, &track)?;
            self.attach_source_sidecars(&source, &entry.path)?;
        }
        self.snapshot()
    }

    fn import_track(&self, source: &Path, track: &ImportTrackInput) -> io::Result<LibraryEntry> {
        let source_stem = source
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "track".to_owned());
        let title = if track.title.trim().is_empty() {
            source_stem.trim()
        } else {
            track.title.trim()
        };
        let artist = track.artist.trim();
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty())
            .ok_or_else(|| invalid_input("Imported audio file has no extension"))?
            .to_owned();

        let mut index = 1u64;
        loop {
            let suffix = (index > 1).then_some(index);
            let stem = compose_track_stem(title, artist, suffix);
            let file_name = OsString::from(format!("{stem}.{extension}"));
            let relative = PathBuf::from(&file_name);
            let destination = self.root.join(&relative);
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(invalid_input("Library destinations cannot be symlinks"));
                    }
                    if metadata.is_file() && files_identical(source, &destination)? {
                        return self.entry(&relative);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match copy_new_file(source, &destination) {
                        Ok(()) => return self.entry(&relative),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                            index = index.checked_add(1).ok_or_else(|| {
                                invalid_input("Too many filename collisions for imported track")
                            })?;
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
            index = index
                .checked_add(1)
                .ok_or_else(|| invalid_input("Too many filename collisions for imported track"))?;
        }
    }

    fn attach_source_sidecars(&self, source: &Path, track_path: &str) -> io::Result<()> {
        let Some(directory) = source.parent() else {
            return Ok(());
        };
        let source_stem = source
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut siblings = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_file() && !file_type.is_symlink() {
                siblings.push(entry.path());
            }
        }
        siblings.sort();

        let destination_stem = Path::new(track_path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let has_lyrics = LYRIC_EXTENSIONS.iter().any(|extension| {
            self.root
                .join(SYNCED_DIRECTORY)
                .join(format!("{destination_stem}.{extension}"))
                .exists()
        });
        if !has_lyrics {
            let lyric = siblings
                .iter()
                .filter(|path| {
                    kind_for_path(path) == Some("lyrics")
                        && path.file_stem().is_some_and(|stem| {
                            stem.to_string_lossy().to_lowercase() == source_stem
                        })
                })
                .min_by_key(|path| {
                    let extension = path
                        .extension()
                        .and_then(|value| value.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let priority = if extension == "lrc" { 0 } else { 1 };
                    (priority, path.as_os_str().to_os_string())
                });
            if let Some(lyric) = lyric {
                self.attach_sidecar(&lyric.to_string_lossy(), track_path)?;
            }
        }

        let has_cover = IMAGE_EXTENSIONS.iter().any(|extension| {
            self.root
                .join(format!("{destination_stem}.{extension}"))
                .exists()
        });
        if !has_cover {
            let pick_cover = |same_name_only: bool| {
                siblings
                    .iter()
                    .filter(|path| kind_for_path(path) == Some("image"))
                    .filter(|path| {
                        let Some(stem) = path.file_stem() else {
                            return false;
                        };
                        let stem = stem.to_string_lossy().to_lowercase();
                        if same_name_only {
                            stem == source_stem
                        } else {
                            GENERIC_COVER_STEMS.contains(&stem.as_str())
                        }
                    })
                    .min_by_key(|path| {
                        let extension = path
                            .extension()
                            .and_then(|value| value.to_str())
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        let priority = IMAGE_EXTENSIONS
                            .iter()
                            .position(|candidate| *candidate == extension)
                            .unwrap_or(IMAGE_EXTENSIONS.len());
                        (priority, path.as_os_str().to_os_string())
                    })
            };
            let cover = pick_cover(true).or_else(|| pick_cover(false));
            if let Some(cover) = cover {
                self.attach_cover(&cover.to_string_lossy(), track_path)?;
            }
        }
        Ok(())
    }

    pub(crate) fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let relative = safe_relative_path(Path::new(path))?;
        let path = self.existing_file(relative)?;
        fs::read(path)
    }

    /// Абсолютный путь к аудиофайлу библиотеки по его относительному пути.
    pub(crate) fn audio_file_path(&self, track_path: &str) -> io::Result<PathBuf> {
        let relative = safe_relative_path(Path::new(track_path))?;
        if kind_for_path(&relative) != Some("audio") {
            return Err(invalid_input(format!("Not an audio track: {track_path}")));
        }
        self.existing_file(relative)
    }

    pub(crate) fn find_cover_entry(&self, track_path: &str) -> io::Result<Option<LibraryEntry>> {
        let stem = self.track_stem(track_path)?;
        let mut candidates = Vec::new();
        for extension in IMAGE_EXTENSIONS {
            candidates.push(PathBuf::from(format!("{stem}.{extension}")));
        }
        for base in GENERIC_COVER_STEMS {
            for extension in IMAGE_EXTENSIONS {
                candidates.push(PathBuf::from(format!("{base}.{extension}")));
            }
        }
        for relative in candidates {
            let full = self.root.join(&relative);
            match fs::symlink_metadata(&full) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(invalid_input("Library cover path is a symlink"));
                }
                Ok(metadata) if metadata.is_file() => return self.entry(&relative).map(Some),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    pub(crate) fn find_lyrics_entry(&self, track_path: &str) -> io::Result<Option<LibraryEntry>> {
        let stem = self.track_stem(track_path)?;
        for extension in LYRIC_EXTENSIONS {
            let relative = PathBuf::from(SYNCED_DIRECTORY).join(format!("{stem}.{extension}"));
            let full = self.root.join(&relative);
            match fs::symlink_metadata(&full) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(invalid_input("Library lyric path is a symlink"));
                }
                Ok(metadata) if metadata.is_file() => return self.entry(&relative).map(Some),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    pub(crate) fn read_lyrics_entry(
        &self,
        track_path: &str,
    ) -> io::Result<Option<(LibraryEntry, String)>> {
        let Some(entry) = self.find_lyrics_entry(track_path)? else {
            return Ok(None);
        };
        let bytes = self.read(&entry.path)?;
        Ok(Some((entry, String::from_utf8_lossy(&bytes).into_owned())))
    }

    pub(crate) fn write_sidecar(
        &self,
        track_path: &str,
        contents: &str,
        synced: bool,
    ) -> io::Result<LibraryEntry> {
        self.create()?;
        let extension = if synced { "lrc" } else { "txt" };
        let sidecar = self.lyrics_sidecar_path(track_path, extension)?;
        let destination = self.writable_path(&sidecar)?;
        fs::write(destination, contents.as_bytes())?;
        self.remove_other_lyrics(track_path, extension)?;
        self.entry(&sidecar)
    }

    pub(crate) fn attach_sidecar(&self, source_path: &str, track_path: &str) -> io::Result<LibraryEntry> {
        self.create()?;
        let source = PathBuf::from(source_path);
        if kind_for_path(&source) != Some("lyrics") || !fs::metadata(&source)?.is_file() {
            return Err(invalid_input("Choose an LRC or TXT lyric file"));
        }
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .ok_or_else(|| invalid_input("The lyric file must have an extension"))?
            .to_ascii_lowercase();
        if !LYRIC_EXTENSIONS.contains(&extension.as_str()) {
            return Err(invalid_input("Choose an LRC or TXT lyric file"));
        }
        let sidecar = self.lyrics_sidecar_path(track_path, &extension)?;
        let destination = self.writable_path(&sidecar)?;
        let same_file =
            destination.exists() && source.canonicalize()? == destination.canonicalize()?;
        if !same_file {
            fs::copy(&source, &destination)?;
        }
        self.remove_other_lyrics(track_path, &extension)?;
        self.entry(&sidecar)
    }

    pub(crate) fn attach_cover(&self, source_path: &str, track_path: &str) -> io::Result<LibraryEntry> {
        self.create()?;
        let source = PathBuf::from(source_path);
        if kind_for_path(&source) != Some("image") || !fs::metadata(&source)?.is_file() {
            return Err(invalid_input("Choose a JPG, PNG or WebP cover image"));
        }
        let extension = source
            .extension()
            .and_then(|extension| extension.to_str())
            .ok_or_else(|| invalid_input("The cover image must have an extension"))?
            .to_ascii_lowercase();
        if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            return Err(invalid_input("Choose a JPG, PNG or WebP cover image"));
        }
        let sidecar = self.cover_sidecar_path(track_path, &extension)?;
        let destination = self.writable_path(&sidecar)?;
        let same_file =
            destination.exists() && source.canonicalize()? == destination.canonicalize()?;
        if !same_file {
            fs::copy(&source, &destination)?;
        }
        self.remove_other_covers(track_path, &extension)?;
        self.entry(&sidecar)
    }

    pub(crate) fn write_cover_bytes(
        &self,
        track_path: &str,
        bytes: &[u8],
        extension: &str,
    ) -> io::Result<LibraryEntry> {
        self.create()?;
        let extension = extension.to_ascii_lowercase();
        if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
            return Err(invalid_input("Choose a JPG, PNG or WebP cover image"));
        }
        if bytes.is_empty() {
            return Err(invalid_input("The cover image is empty"));
        }
        let sidecar = self.cover_sidecar_path(track_path, &extension)?;
        let destination = self.writable_path(&sidecar)?;
        fs::write(&destination, bytes)?;
        self.remove_other_covers(track_path, &extension)?;
        self.entry(&sidecar)
    }

    fn remove_other_covers(&self, track_path: &str, keep: &str) -> io::Result<()> {
        let stem = self.track_stem(track_path)?;
        for other in IMAGE_EXTENSIONS {
            if *other == keep {
                continue;
            }
            let relative = PathBuf::from(format!("{stem}.{other}"));
            let obsolete = self.root.join(relative);
            match fs::symlink_metadata(&obsolete) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(invalid_input("Library cover path is a symlink"));
                }
                Ok(metadata) if metadata.is_file() => fs::remove_file(obsolete)?,
                Ok(_) => return Err(invalid_input("Library cover path is not a regular file")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn remove_other_lyrics(&self, track_path: &str, keep: &str) -> io::Result<()> {
        let stem = self.track_stem(track_path)?;
        for other in LYRIC_EXTENSIONS {
            if *other == keep {
                continue;
            }
            let relative = PathBuf::from(SYNCED_DIRECTORY).join(format!("{stem}.{other}"));
            let obsolete = self.root.join(relative);
            match fs::symlink_metadata(&obsolete) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(invalid_input("Library lyric path is a symlink"));
                }
                Ok(metadata) if metadata.is_file() => fs::remove_file(obsolete)?,
                Ok(_) => return Err(invalid_input("Library lyric path is not a regular file")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn track_stem(&self, track_path: &str) -> io::Result<String> {
        let track = safe_relative_path(Path::new(track_path))?;
        let existing_track = self.existing_file(track)?;
        if kind_for_path(&existing_track) != Some("audio") {
            return Err(invalid_input(
                "Lyrics can only be attached to a library audio file",
            ));
        }
        track
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.is_empty())
            .ok_or_else(|| invalid_input("Library audio file has no name"))
    }

    fn cover_sidecar_path(&self, track_path: &str, extension: &str) -> io::Result<PathBuf> {
        let stem = self.track_stem(track_path)?;
        Ok(PathBuf::from(format!("{stem}.{extension}")))
    }

    fn lyrics_sidecar_path(&self, track_path: &str, extension: &str) -> io::Result<PathBuf> {
        let stem = self.track_stem(track_path)?;
        Ok(PathBuf::from(SYNCED_DIRECTORY).join(format!("{stem}.{extension}")))
    }

    fn entry(&self, relative: &Path) -> io::Result<LibraryEntry> {
        let path = self.existing_file(relative)?;
        let canonical_root = self.root.canonicalize()?;
        entry_from_path(&canonical_root, &path)
    }

    fn existing_file(&self, relative: &Path) -> io::Result<PathBuf> {
        let relative = safe_relative_path(relative)?;
        let canonical_root = self.root.canonicalize()?;
        let path = self.root.join(relative).canonicalize()?;
        if !path.starts_with(&canonical_root) {
            return Err(invalid_input("Library path escapes the managed root"));
        }
        if !fs::metadata(&path)?.is_file() {
            return Err(invalid_input("Library path is not a regular file"));
        }
        Ok(path)
    }

    fn writable_path(&self, relative: &Path) -> io::Result<PathBuf> {
        let relative = safe_relative_path(relative)?;
        self.ensure_directory(relative.parent().unwrap_or_else(|| Path::new("")))?;
        let destination = self.root.join(relative);
        if let Ok(metadata) = fs::symlink_metadata(&destination) {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(invalid_input("Library write target is not a regular file"));
            }
        }
        Ok(destination)
    }

    fn ensure_directory(&self, relative: &Path) -> io::Result<()> {
        self.create()?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(invalid_input("Invalid library directory path"));
            };
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() || !metadata.is_dir() {
                        return Err(invalid_input("Library directory contains an unsafe entry"));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&current)?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Переносит файлы старой вложенной библиотеки (`music/...`) в плоский
    /// корень, а тексты — в `synced/`. Одинаковые копии удаляются.
    fn migrate_legacy_layout(&self) -> io::Result<()> {
        let mut files = Vec::new();
        collect_supported_files(&self.root, &mut files)?;
        files.sort_by(|left, right| {
            migration_priority(&self.root, left)
                .cmp(&migration_priority(&self.root, right))
                .then_with(|| left.cmp(right))
        });
        for path in files {
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                continue;
            }
            match kind_for_path(&path) {
                Some("audio") => self.migrate_legacy_audio(&path)?,
                Some("lyrics") => self.migrate_legacy_lyrics(&path)?,
                Some("image") => self.migrate_legacy_image(&path)?,
                _ => {}
            }
        }
        remove_empty_subdirectories(&self.root)?;
        Ok(())
    }

    fn migrate_legacy_audio(&self, source: &Path) -> io::Result<()> {
        if source.parent() == Some(self.root.as_path()) {
            return Ok(());
        }
        let file_name = source
            .file_name()
            .ok_or_else(|| invalid_input("Library audio file has no filename"))?;
        let mut index = 1u64;
        loop {
            let candidate_name = if index == 1 {
                file_name.to_os_string()
            } else {
                suffixed_audio_filename(file_name, index)
            };
            let destination = self.root.join(&candidate_name);
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(invalid_input("Library destinations cannot be symlinks"));
                    }
                    if metadata.is_file() && files_identical(source, &destination)? {
                        fs::remove_file(source)?;
                        return Ok(());
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    move_file(source, &destination)?;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            index = index
                .checked_add(1)
                .ok_or_else(|| invalid_input("Too many legacy library collisions"))?;
        }
    }

    fn migrate_legacy_lyrics(&self, source: &Path) -> io::Result<()> {
        let synced = self.root.join(SYNCED_DIRECTORY);
        let destination = synced.join(
            source
                .file_name()
                .ok_or_else(|| invalid_input("Library lyric file has no filename"))?,
        );
        if source == destination {
            return Ok(());
        }
        self.ensure_directory(Path::new(SYNCED_DIRECTORY))?;
        match fs::symlink_metadata(&destination) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(invalid_input("Library lyric path is a symlink"));
                }
                if !metadata.is_file() {
                    return Err(invalid_input("Library lyric path is not a regular file"));
                }
                // В synced/ уже лежит более новый вариант; старую копию убираем.
                fs::remove_file(source)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                move_file(source, &destination)?;
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn migrate_legacy_image(&self, source: &Path) -> io::Result<()> {
        if source.parent() == Some(self.root.as_path()) {
            return Ok(());
        }
        let destination = self.root.join(
            source
                .file_name()
                .ok_or_else(|| invalid_input("Library image file has no filename"))?,
        );
        match fs::symlink_metadata(&destination) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(invalid_input("Library image path is a symlink"));
                }
                if !metadata.is_file() {
                    return Err(invalid_input("Library image path is not a regular file"));
                }
                fs::remove_file(source)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                move_file(source, &destination)?;
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

fn default_library_root() -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let data_root = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| invalid_input("APPDATA is not available"))?;

    #[cfg(not(target_os = "windows"))]
    let data_root = if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(path)
    } else {
        PathBuf::from(
            std::env::var_os("HOME")
                .ok_or_else(|| invalid_input("Neither XDG_DATA_HOME nor HOME is available"))?,
        )
        .join(".local")
        .join("share")
    };

    Ok(data_root.join("slmr").join("assets").join("music"))
}

fn safe_relative_path(path: &Path) -> io::Result<&Path> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || !path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(invalid_input("Expected a safe relative library path"));
    }
    Ok(path)
}

fn kind_for_path(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        Some("audio")
    } else if LYRIC_EXTENSIONS.contains(&extension.as_str()) {
        Some("lyrics")
    } else if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some("image")
    } else {
        None
    }
}

fn migration_priority(root: &Path, path: &Path) -> (u8, usize) {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let synced_lyrics = kind_for_path(path) == Some("lyrics")
        && relative.parent() == Some(Path::new(SYNCED_DIRECTORY));
    let group = if synced_lyrics { 0 } else { 1 };
    (group, relative.components().count())
}

fn collect_supported_files(directory: &Path, output: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_supported_files(&path, output)?;
        } else if file_type.is_file() && kind_for_path(&path).is_some() {
            output.push(path);
        }
    }
    Ok(())
}

pub(crate) fn track_info_from_file_name(file_name: &str) -> (String, String) {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse_track_stem(&stem)
}

fn parse_track_stem(stem: &str) -> (String, String) {
    let close = match stem.rfind(')') {
        Some(index) => index,
        None => return (stem.trim().to_owned(), String::new()),
    };
    let open = match stem[..close].rfind('(') {
        Some(index) => index,
        None => return (stem.trim().to_owned(), String::new()),
    };
    if open + 1 >= close {
        return (stem.trim().to_owned(), String::new());
    }
    (
        stem[..open].trim().to_owned(),
        stem[open + 1..close].trim().to_owned(),
    )
}

fn sanitize_filename_part(value: &str) -> String {
    let mut output = String::new();
    for symbol in value.trim().chars() {
        if symbol.is_control()
            || matches!(symbol, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            output.push('_');
        } else {
            output.push(symbol);
        }
    }
    let trimmed = output.trim_matches(|symbol: char| symbol == '.' || symbol.is_whitespace());
    let limited = trimmed
        .chars()
        .take(MAX_FILENAME_PART_CHARS)
        .collect::<String>();
    limited
        .trim_matches(|symbol: char| symbol == '.' || symbol.is_whitespace())
        .to_owned()
}

fn is_reserved_windows_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit()
            && base.as_bytes()[3] != b'0')
}

fn compose_track_stem(title: &str, artist: &str, suffix: Option<u64>) -> String {
    let title = sanitize_filename_part(title);
    let artist = sanitize_filename_part(artist);
    let mut stem = if title.is_empty() {
        "track".to_owned()
    } else {
        title
    };
    if let Some(suffix) = suffix {
        stem.push_str(&format!(" ({suffix})"));
    }
    if !artist.is_empty() {
        stem.push_str(&format!(" ({artist})"));
    }
    if is_reserved_windows_stem(&stem) {
        stem.insert(0, '_');
    }
    stem
}

fn suffixed_audio_filename(file_name: &std::ffi::OsStr, index: u64) -> OsString {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (title, artist) = parse_track_stem(&stem);
    let mut name = OsString::from(compose_track_stem(&title, &artist, Some(index)));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    name
}

fn move_file(source: &Path, destination: &Path) -> io::Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(source, destination).is_ok() {
        return Ok(());
    }
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    drop(input);
    fs::remove_file(source)?;
    Ok(())
}

fn remove_empty_subdirectories(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        remove_empty_subdirectories(&path)?;
        if fs::read_dir(&path)?.next().is_none() {
            fs::remove_dir(&path)?;
        }
    }
    Ok(())
}

fn entry_from_path(root: &Path, path: &Path) -> io::Result<LibraryEntry> {
    let metadata = fs::metadata(path)?;
    let relative = path
        .strip_prefix(root)
        .map_err(|error| invalid_input(format!("Library path is outside its root: {error}")))?;
    let path = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let name = relative
        .file_name()
        .ok_or_else(|| invalid_input("Library file has no filename"))?
        .to_string_lossy()
        .into_owned();
    let last_modified = metadata
        .modified()
        .unwrap_or(UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64;
    let kind = kind_for_path(Path::new(&path))
        .ok_or_else(|| invalid_input("Unsupported library file extension"))?
        .to_owned();
    Ok(LibraryEntry {
        path,
        name,
        size: metadata.len(),
        last_modified,
        kind,
    })
}

fn files_identical(left: &Path, right: &Path) -> io::Result<bool> {
    if fs::metadata(left)?.len() != fs::metadata(right)?.len() {
        return Ok(false);
    }
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    let mut left_buffer = [0u8; COMPARISON_BUFFER_SIZE];
    let mut right_buffer = [0u8; COMPARISON_BUFFER_SIZE];
    loop {
        let left_read = left.read(&mut left_buffer)?;
        let right_read = right.read(&mut right_buffer)?;
        if left_read != right_read || left_buffer[..left_read] != right_buffer[..right_read] {
            return Ok(false);
        }
        if left_read == 0 {
            return Ok(true);
        }
    }
}

fn copy_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    let mut source = File::open(source)?;
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    io::copy(&mut source, &mut destination)?;
    destination.sync_all()
}

fn invalid_input(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn require_main_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Unavailable in this window".into())
    }
}

async fn run_blocking<T, F>(operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn library_snapshot(window: WebviewWindow) -> Result<LibrarySnapshot, String> {
    require_main_window(&window)?;
    run_blocking(|| Library::managed()?.snapshot()).await
}

#[tauri::command]
pub async fn library_inspect(
    window: WebviewWindow,
    paths: Vec<String>,
) -> Result<Vec<ImportCandidate>, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.inspect(paths)).await
}

#[tauri::command]
pub async fn library_import(
    window: WebviewWindow,
    tracks: Vec<ImportTrackInput>,
) -> Result<LibrarySnapshot, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.import(tracks)).await
}

#[tauri::command]
pub async fn library_read(
    window: WebviewWindow,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.read(&path))
        .await
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
pub async fn library_write_lyrics(
    window: WebviewWindow,
    track_path: String,
    contents: String,
    synced: bool,
) -> Result<LibraryEntry, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.write_sidecar(&track_path, &contents, synced)).await
}

#[tauri::command]
pub async fn library_attach_lyrics(
    window: WebviewWindow,
    source_path: String,
    track_path: String,
) -> Result<LibraryEntry, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.attach_sidecar(&source_path, &track_path)).await
}

#[tauri::command]
pub async fn library_attach_cover(
    window: WebviewWindow,
    covers: tauri::State<'_, CoverState>,
    source_path: String,
    track_path: String,
) -> Result<LibraryEntry, String> {
    require_main_window(&window)?;
    let covers = covers.inner().clone();
    run_blocking(move || {
        let library = Library::managed()?;
        covers.attach_user_cover(&library, &source_path, &track_path)
    })
    .await
}

#[tauri::command]
pub async fn library_fetch_cover(
    window: WebviewWindow,
    covers: tauri::State<'_, CoverState>,
    track_path: String,
    title: String,
    artist: String,
) -> Result<LibraryEntry, String> {
    require_main_window(&window)?;
    let covers = covers.inner().clone();
    run_blocking(move || {
        if covers.is_user_chosen(&track_path)? {
            return Err(invalid_input(
                "The track already has a manually chosen cover",
            ));
        }
        let library = Library::managed()?;
        let query = CoverQuery { title, artist };
        let mut transport = ReqwestTransport::new().map_err(io::Error::other)?;
        let settings = HttpSettings {
            retries: 1,
            request_budget_ms: 15_000,
            ..HttpSettings::default()
        };
        let mut client = HttpClient::new(&mut transport, settings);
        let image = covers::fetch(&mut client, &query).map_err(io::Error::other)?;
        covers.write_fetched_cover(&library, &track_path, &image.bytes, image.extension)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory {
        path: PathBuf,
    }

    impl TestDirectory {
        fn new(name: &str) -> Self {
            let sequence = NEXT_TEST_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "slmr-library-{name}-{}-{sequence}",
                std::process::id()
            ));
            Self { path }
        }

        fn library(&self) -> Library {
            Library::at(self.path.join("music"))
        }

        fn write(&self, relative: &str, contents: &[u8]) -> PathBuf {
            let path = self.path.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn track(source: &Path, title: &str, artist: &str) -> ImportTrackInput {
        ImportTrackInput {
            source_path: source.to_string_lossy().into_owned(),
            title: title.to_owned(),
            artist: artist.to_owned(),
        }
    }

    #[test]
    fn snapshot_creates_empty_managed_directory() {
        let test = TestDirectory::new("snapshot");
        let library = test.library();
        let snapshot = library.snapshot().unwrap();
        assert!(library.root.is_dir());
        assert_eq!(snapshot.root, library.root.to_string_lossy());
        assert!(snapshot.files.is_empty());
    }

    #[test]
    fn inspect_finds_audio_recursively_and_parses_metadata() {
        let test = TestDirectory::new("inspect");
        test.write("source/First Song (Artist).mp3", b"first");
        test.write("source/nested/(Only Artist).FLAC", b"second");
        test.write("source/nested/notes.lrc", b"[00:01.00]note");
        let source = test.path.join("source");
        let candidates = test
            .library()
            .inspect(vec![source.to_string_lossy().into_owned()])
            .unwrap();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].file_name, "First Song (Artist).mp3");
        assert_eq!(candidates[0].title, "First Song");
        assert_eq!(candidates[0].artist, "Artist");
        assert_eq!(candidates[1].file_name, "(Only Artist).FLAC");
        assert_eq!(candidates[1].title, "");
        assert_eq!(candidates[1].artist, "Only Artist");
    }

    #[test]
    fn import_uses_edited_metadata_and_flat_layout() {
        let test = TestDirectory::new("import");
        let first = test.write("source/first.mp3", b"first");
        let second = test.write("source/nested/second.FLAC", b"second");
        let library = test.library();
        let snapshot = library
            .import(vec![
                track(&first, "Новый трек", "Тёмный принц"),
                track(&second, "Второй", ""),
            ])
            .unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, ["Второй.FLAC", "Новый трек (Тёмный принц).mp3"]);
        assert_eq!(
            fs::read(test.path.join("music/Новый трек (Тёмный принц).mp3")).unwrap(),
            b"first"
        );
        assert!(!test.path.join("music/nested").exists());
        assert_eq!(snapshot.files[0].kind, "audio");
    }

    #[test]
    fn import_copies_matching_lyrics_and_cover_sidecars() {
        let test = TestDirectory::new("import-sidecars");
        let audio = test.write("source/Track (Source).wav", b"audio");
        test.write("source/Track (Source).lrc", b"[00:01.00]local");
        test.write("source/Track (Source).png", b"cover");
        let library = test.library();
        let snapshot = library
            .import(vec![track(&audio, "Edited", "Artist")])
            .unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "Edited (Artist).png",
                "Edited (Artist).wav",
                "synced/Edited (Artist).lrc"
            ]
        );
        assert_eq!(
            fs::read(test.path.join("music/synced/Edited (Artist).lrc")).unwrap(),
            b"[00:01.00]local"
        );
        assert_eq!(
            fs::read(test.path.join("music/Edited (Artist).png")).unwrap(),
            b"cover"
        );
    }

    #[test]
    fn collisions_reuse_identical_files_and_suffix_before_artist() {
        let test = TestDirectory::new("collisions");
        for (directory, contents) in [
            ("one", b"same".as_slice()),
            ("two", b"same".as_slice()),
            ("three", b"different".as_slice()),
            ("four", b"third".as_slice()),
        ] {
            test.write(&format!("{directory}/song.mp3"), contents);
        }
        let library = test.library();
        let sources = ["one", "two", "three", "four"]
            .iter()
            .map(|directory| {
                track(
                    &test.path.join(directory).join("song.mp3"),
                    "song",
                    "Artist",
                )
            })
            .collect();
        let snapshot = library.import(sources).unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "song (2) (Artist).mp3",
                "song (3) (Artist).mp3",
                "song (Artist).mp3"
            ]
        );
        assert_eq!(
            fs::read(test.path.join("music/song (Artist).mp3")).unwrap(),
            b"same"
        );
        assert_eq!(
            fs::read(test.path.join("music/song (2) (Artist).mp3")).unwrap(),
            b"different"
        );
        assert_eq!(
            fs::read(test.path.join("music/song (3) (Artist).mp3")).unwrap(),
            b"third"
        );
    }

    #[test]
    fn reads_allow_only_safe_relative_paths_inside_root() {
        let test = TestDirectory::new("reads");
        test.write("music/nested/song.mp3", b"managed");
        test.write("outside.mp3", b"outside");
        let library = test.library();
        // Чтение до снимка не запускает миграцию и работает по старому пути.
        assert_eq!(library.read("nested/song.mp3").unwrap(), b"managed");
        assert!(library.read("../outside.mp3").is_err());
        assert!(library.read("nested/../../outside.mp3").is_err());
        assert!(library.read("/outside.mp3").is_err());
        let absolute = test.path.join("outside.mp3").to_string_lossy().into_owned();
        assert!(library.read(&absolute).is_err());
    }

    #[test]
    fn legacy_nested_library_is_flattened_on_snapshot() {
        let test = TestDirectory::new("migration");
        test.write("music/nested/Song (Artist).mp3", b"audio");
        test.write("music/nested/Song (Artist).lrc", b"nested lyrics");
        test.write("music/Song (Artist).lrc", b"old root lyrics");
        test.write("music/nested/Song (Artist).jpg", b"cover");
        test.write("music/synced/Other.lrc", b"synced lyrics");
        let library = test.library();
        let snapshot = library.snapshot().unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "Song (Artist).jpg",
                "Song (Artist).mp3",
                "synced/Other.lrc",
                "synced/Song (Artist).lrc"
            ]
        );
        assert_eq!(
            fs::read(test.path.join("music/Song (Artist).mp3")).unwrap(),
            b"audio"
        );
        assert_eq!(
            fs::read(test.path.join("music/synced/Song (Artist).lrc")).unwrap(),
            b"old root lyrics"
        );
        assert!(!test.path.join("music/nested").exists());
    }

    #[test]
    fn existing_synced_lyrics_win_over_legacy_music_folder_lyrics() {
        let test = TestDirectory::new("migration-synced");
        test.write("music/music/Song (Artist).mp3", b"audio");
        test.write("music/music/Song (Artist).lrc", b"old nested lyrics");
        test.write("music/music/Song (Artist).jpg", b"nested cover");
        test.write("music/synced/Song (Artist).lrc", b"new synced lyrics");
        test.write("music/music/Other.mp3", b"other audio");
        let library = test.library();
        let snapshot = library.snapshot().unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "Other.mp3",
                "Song (Artist).jpg",
                "Song (Artist).mp3",
                "synced/Song (Artist).lrc"
            ]
        );
        assert_eq!(
            fs::read(test.path.join("music/synced/Song (Artist).lrc")).unwrap(),
            b"new synced lyrics"
        );
        assert!(!test.path.join("music/music").exists());
    }

    #[test]
    fn import_prefers_same_name_cover_over_generic_folder_cover() {
        let test = TestDirectory::new("import-cover-priority");
        let audio = test.write("source/Track (Source).wav", b"audio");
        test.write("source/Track (Source).png", b"same name");
        test.write("source/cover.jpg", b"generic");
        let library = test.library();
        library
            .import(vec![track(&audio, "Edited", "Artist")])
            .unwrap();
        assert_eq!(
            fs::read(test.path.join("music/Edited (Artist).png")).unwrap(),
            b"same name"
        );
    }

    #[test]
    fn cover_sidecars_can_be_attached_and_replaced() {
        let test = TestDirectory::new("covers");
        test.write("music/song.mp3", b"audio");
        let library = test.library();
        let png = test.write("chosen.png", b"png");
        let attached = library
            .attach_cover(&png.to_string_lossy(), "song.mp3")
            .unwrap();
        assert_eq!(attached.path, "song.png");
        assert_eq!(attached.kind, "image");
        assert_eq!(fs::read(test.path.join("music/song.png")).unwrap(), b"png");
        let jpg = test.write("replacement.jpg", b"jpg");
        let replaced = library
            .attach_cover(&jpg.to_string_lossy(), "song.mp3")
            .unwrap();
        assert_eq!(replaced.path, "song.jpg");
        assert!(!test.path.join("music/song.png").exists());
        assert_eq!(fs::read(test.path.join("music/song.jpg")).unwrap(), b"jpg");
    }

    #[test]
    fn downloaded_cover_bytes_replace_existing_cover_sidecars() {
        let test = TestDirectory::new("cover-bytes");
        test.write("music/song.mp3", b"audio");
        let library = test.library();
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let written = library.write_cover_bytes("song.mp3", &png, "png").unwrap();
        assert_eq!(written.path, "song.png");
        assert_eq!(written.kind, "image");
        assert_eq!(written.size, png.len() as u64);
        assert_eq!(fs::read(test.path.join("music/song.png")).unwrap(), png);

        let jpg = [0xFF, 0xD8, 0xFF, 0xE0];
        let replaced = library.write_cover_bytes("song.mp3", &jpg, "JPG").unwrap();
        assert_eq!(replaced.path, "song.jpg");
        assert!(!test.path.join("music/song.png").exists());
        assert_eq!(fs::read(test.path.join("music/song.jpg")).unwrap(), jpg);

        assert!(library.write_cover_bytes("song.mp3", &jpg, "gif").is_err());
        assert!(library.write_cover_bytes("song.mp3", &[], "png").is_err());
        assert!(
            library
                .write_cover_bytes("../song.mp3", &jpg, "jpg")
                .is_err()
        );
        assert!(
            library
                .write_cover_bytes("missing.mp3", &jpg, "jpg")
                .is_err()
        );
    }

    #[test]
    fn manual_cover_choice_blocks_later_downloaded_cover() {
        let test = TestDirectory::new("cover-state");
        test.write("music/song.mp3", b"audio");
        let library = test.library();
        let covers = CoverState::default();
        let manual = test.write("manual.jpg", b"manual");
        let invalid = test.write("manual.txt", b"not an image");

        assert!(
            covers
                .attach_user_cover(&library, &invalid.to_string_lossy(), "song.mp3",)
                .is_err()
        );
        assert!(!covers.is_user_chosen("song.mp3").unwrap());

        let attached = covers
            .attach_user_cover(&library, &manual.to_string_lossy(), "song.mp3")
            .unwrap();
        assert_eq!(attached.path, "song.jpg");
        assert!(covers.is_user_chosen("song.mp3").unwrap());

        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(
            covers
                .write_fetched_cover(&library, "song.mp3", &png, "png")
                .is_err()
        );
        assert_eq!(
            fs::read(test.path.join("music/song.jpg")).unwrap(),
            b"manual"
        );
        assert!(!test.path.join("music/song.png").exists());
    }

    #[test]
    fn failed_manual_cover_does_not_block_downloaded_cover() {
        let test = TestDirectory::new("cover-state-fallback");
        test.write("music/song.mp3", b"audio");
        let library = test.library();
        let covers = CoverState::default();
        let missing = test.path.join("missing.png");
        assert!(
            covers
                .attach_user_cover(&library, &missing.to_string_lossy(), "song.mp3")
                .is_err()
        );
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let written = covers
            .write_fetched_cover(&library, "song.mp3", &png, "png")
            .unwrap();
        assert_eq!(written.path, "song.png");
        assert_eq!(fs::read(test.path.join("music/song.png")).unwrap(), png);
    }

    #[test]
    fn unicode_lrc_sidecars_can_be_written_replaced_and_attached_in_synced() {
        let test = TestDirectory::new("lyrics");
        let source = test.write("source/song.mp3", b"audio");
        let library = test.library();
        library
            .import(vec![track(&source, "歌曲", "歌手")])
            .unwrap();
        let track_path = "歌曲 (歌手).mp3";
        let first = "[00:01.00]第一行\n";
        let written = library.write_sidecar(track_path, first, true).unwrap();
        assert_eq!(written.path, "synced/歌曲 (歌手).lrc");
        assert_eq!(written.kind, "lyrics");
        assert_eq!(written.size, first.len() as u64);
        let second = "[00:02.00]第二行\n";
        library.write_sidecar(track_path, second, true).unwrap();
        assert_eq!(
            fs::read_to_string(test.path.join("music/synced/歌曲 (歌手).lrc")).unwrap(),
            second
        );
        let plain = "文本\n";
        let text = library.write_sidecar(track_path, plain, false).unwrap();
        assert_eq!(text.path, "synced/歌曲 (歌手).txt");
        assert!(!test.path.join("music/synced/歌曲 (歌手).lrc").exists());
        let third = "[00:03.00]附件行\n";
        let attachment = test.write("chosen.LRC", third.as_bytes());
        let attached = library
            .attach_sidecar(&attachment.to_string_lossy(), track_path)
            .unwrap();
        assert_eq!(attached.path, "synced/歌曲 (歌手).lrc");
        assert_eq!(
            fs::read_to_string(test.path.join("music/synced/歌曲 (歌手).lrc")).unwrap(),
            third
        );
        assert!(!test.path.join("music/synced/歌曲 (歌手).txt").exists());
    }

    #[test]
    fn filename_sanitization_limits_parts_and_avoids_reserved_names() {
        let test = TestDirectory::new("names");
        let source = test.write("source/input.mp3", b"audio");
        let library = test.library();
        let snapshot = library
            .import(vec![track(&source, "AC/DC: Live?  ", "CON")])
            .unwrap();
        assert_eq!(snapshot.files[0].path, "AC_DC_ Live_ (CON).mp3");
        let reserved = library.import(vec![track(&source, "CON", "")]).unwrap();
        assert!(
            reserved
                .files
                .iter()
                .any(|entry| entry.path == "_CON (2).mp3" || entry.path == "_CON.mp3")
        );
    }
}
