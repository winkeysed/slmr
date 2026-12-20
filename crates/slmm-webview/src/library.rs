use serde::Serialize;
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};
use tauri::WebviewWindow;

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "aac", "ogg", "opus", "flac"];
const LYRIC_EXTENSIONS: &[&str] = &["lrc", "txt"];
const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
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

struct Library {
    root: PathBuf,
}

impl Library {
    fn managed() -> io::Result<Self> {
        Ok(Self::at(default_library_root()?))
    }

    fn at(root: PathBuf) -> Self {
        Self { root }
    }

    fn create(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)
    }

    fn snapshot(&self) -> io::Result<LibrarySnapshot> {
        self.create()?;
        let mut paths = Vec::new();
        collect_supported_files(&self.root, &mut paths)?;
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

    fn import(&self, paths: Vec<String>) -> io::Result<LibrarySnapshot> {
        self.create()?;
        for selected in paths {
            let source = PathBuf::from(selected);
            let metadata = fs::metadata(&source)?;
            if metadata.is_dir() {
                let mut sources = Vec::new();
                collect_supported_files(&source, &mut sources)?;
                for file in sources {
                    let relative = file.strip_prefix(&source).map_err(|error| {
                        invalid_input(format!("Cannot relativize imported path: {error}"))
                    })?;
                    self.import_file(&file, relative)?;
                }
            } else if metadata.is_file() {
                if let Some(name) = source.file_name() {
                    self.import_file(&source, Path::new(name))?;
                }
            }
        }
        self.snapshot()
    }

    fn import_file(&self, source: &Path, relative: &Path) -> io::Result<Option<LibraryEntry>> {
        if kind_for_path(source).is_none() {
            return Ok(None);
        }
        let relative = safe_relative_path(relative)?;
        self.ensure_directory(relative.parent().unwrap_or_else(|| Path::new("")))?;
        let mut candidate = relative.to_path_buf();
        let mut suffix = 2u64;
        loop {
            let destination = self.root.join(&candidate);
            match fs::symlink_metadata(&destination) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(invalid_input("Library destinations cannot be symlinks"));
                    }
                    if metadata.is_file() && files_identical(source, &destination)? {
                        return self.entry(&candidate).map(Some);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match copy_new_file(source, &destination) {
                        Ok(()) => return self.entry(&candidate).map(Some),
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                        Err(error) => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
            candidate = suffixed_path(relative, suffix);
            suffix = suffix.checked_add(1).ok_or_else(|| {
                invalid_input("Too many filename collisions for imported library file")
            })?;
        }
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let relative = safe_relative_path(Path::new(path))?;
        let path = self.existing_file(relative)?;
        fs::read(path)
    }

    fn write_sidecar(
        &self,
        track_path: &str,
        contents: &str,
        synced: bool,
    ) -> io::Result<LibraryEntry> {
        self.create()?;
        let extension = if synced { "lrc" } else { "txt" };
        let sidecar = self.sidecar_path(track_path, extension)?;
        let destination = self.writable_path(&sidecar)?;
        fs::write(destination, contents.as_bytes())?;
        self.entry(&sidecar)
    }

    fn attach_sidecar(&self, source_path: &str, track_path: &str) -> io::Result<LibraryEntry> {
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
        let sidecar = self.sidecar_path(track_path, &extension)?;
        let destination = self.writable_path(&sidecar)?;
        let same_file =
            destination.exists() && source.canonicalize()? == destination.canonicalize()?;
        if !same_file {
            fs::copy(&source, &destination)?;
        }
        self.entry(&sidecar)
    }

    fn attach_cover(&self, source_path: &str, track_path: &str) -> io::Result<LibraryEntry> {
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
        let sidecar = self.sidecar_path(track_path, &extension)?;
        let destination = self.writable_path(&sidecar)?;
        let same_file =
            destination.exists() && source.canonicalize()? == destination.canonicalize()?;
        if !same_file {
            fs::copy(&source, &destination)?;
        }
        for other in IMAGE_EXTENSIONS {
            if *other == extension.as_str() {
                continue;
            }
            let obsolete = self.writable_path(&self.sidecar_path(track_path, other)?)?;
            if obsolete.exists() {
                fs::remove_file(obsolete)?;
            }
        }
        self.entry(&sidecar)
    }

    fn sidecar_path(&self, track_path: &str, extension: &str) -> io::Result<PathBuf> {
        let track = safe_relative_path(Path::new(track_path))?;
        let existing_track = self.existing_file(track)?;
        if kind_for_path(&existing_track) != Some("audio") {
            return Err(invalid_input(
                "Lyrics can only be attached to a library audio file",
            ));
        }
        let mut sidecar = track.to_path_buf();
        sidecar.set_extension(extension);
        Ok(sidecar)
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

fn suffixed_path(path: &Path, suffix: u64) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(" ({suffix})"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(OsString::from(name))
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
pub async fn library_import(
    window: WebviewWindow,
    paths: Vec<String>,
) -> Result<LibrarySnapshot, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.import(paths)).await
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
    source_path: String,
    track_path: String,
) -> Result<LibraryEntry, String> {
    require_main_window(&window)?;
    run_blocking(move || Library::managed()?.attach_cover(&source_path, &track_path)).await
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
    fn recursive_import_preserves_subpaths_and_sorts_snapshot() {
        let test = TestDirectory::new("recursive");
        test.write("source/first.mp3", b"first");
        test.write("source/nested/second.FLAC", b"second");
        test.write("source/nested/notes.lrc", b"[00:01.00]note");
        test.write("source/nested/ignored.exe", b"ignored");
        let snapshot = test
            .library()
            .import(vec![
                test.path.join("source").to_string_lossy().into_owned(),
            ])
            .unwrap();
        let paths = snapshot
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            ["first.mp3", "nested/notes.lrc", "nested/second.FLAC"]
        );
        assert_eq!(snapshot.files[0].kind, "audio");
        assert_eq!(snapshot.files[1].kind, "lyrics");
        assert_eq!(snapshot.files[2].name, "second.FLAC");
        assert_eq!(snapshot.files[2].size, 6);
        assert!(snapshot.files.iter().all(|entry| entry.last_modified > 0));
        assert_eq!(
            fs::read(test.path.join("music/nested/second.FLAC")).unwrap(),
            b"second"
        );
    }

    #[test]
    fn collisions_reuse_identical_files_and_suffix_different_content() {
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
        let snapshot = library
            .import(
                ["one", "two", "three", "four"]
                    .iter()
                    .map(|directory| {
                        test.path
                            .join(directory)
                            .join("song.mp3")
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect(),
            )
            .unwrap();
        assert_eq!(snapshot.files.len(), 3);
        assert_eq!(fs::read(test.path.join("music/song.mp3")).unwrap(), b"same");
        assert_eq!(
            fs::read(test.path.join("music/song (2).mp3")).unwrap(),
            b"different"
        );
        assert_eq!(
            fs::read(test.path.join("music/song (3).mp3")).unwrap(),
            b"third"
        );
    }

    #[test]
    fn reads_allow_only_safe_relative_paths_inside_root() {
        let test = TestDirectory::new("reads");
        test.write("music/nested/song.mp3", b"managed");
        test.write("outside.mp3", b"outside");
        let library = test.library();
        assert_eq!(library.read("nested/song.mp3").unwrap(), b"managed");
        assert!(library.read("../outside.mp3").is_err());
        assert!(library.read("nested/../../outside.mp3").is_err());
        assert!(library.read("/outside.mp3").is_err());
        let absolute = test.path.join("outside.mp3").to_string_lossy().into_owned();
        assert!(library.read(&absolute).is_err());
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
    fn unicode_lrc_sidecars_can_be_written_replaced_and_attached() {
        let test = TestDirectory::new("lyrics");
        let directory = "\u{97f3}\u{4e50}";
        let stem = "\u{6b4c}\u{66f2}";
        test.write(&format!("source/{directory}/{stem}.mp3"), b"audio");
        let library = test.library();
        library
            .import(vec![
                test.path.join("source").to_string_lossy().into_owned(),
            ])
            .unwrap();
        let track = format!("{directory}/{stem}.mp3");
        let first = "[00:01.00]\u{7b2c}\u{4e00}\u{884c}\n";
        let second = "[00:02.00]\u{7b2c}\u{4e8c}\u{884c}\n";
        let written = library.write_sidecar(&track, first, true).unwrap();
        assert_eq!(written.path, format!("{directory}/{stem}.lrc"));
        assert_eq!(written.kind, "lyrics");
        assert_eq!(written.size, first.len() as u64);
        library.write_sidecar(&track, second, true).unwrap();
        assert_eq!(
            fs::read_to_string(
                test.path
                    .join("music")
                    .join(directory)
                    .join(format!("{stem}.lrc"))
            )
            .unwrap(),
            second
        );
        let plain = "\u{6587}\u{672c}\n";
        let text = library.write_sidecar(&track, plain, false).unwrap();
        assert_eq!(text.path, format!("{directory}/{stem}.txt"));
        let third = "[00:03.00]\u{9644}\u{4ef6}\u{884c}\n";
        let attachment = test.write("chosen.LRC", third.as_bytes());
        let attached = library
            .attach_sidecar(&attachment.to_string_lossy(), &track)
            .unwrap();
        assert_eq!(attached.path, format!("{directory}/{stem}.lrc"));
        assert_eq!(
            fs::read_to_string(
                test.path
                    .join("music")
                    .join(directory)
                    .join(format!("{stem}.lrc"))
            )
            .unwrap(),
            third
        );
        assert_eq!(
            fs::read_to_string(
                test.path
                    .join("music")
                    .join(directory)
                    .join(format!("{stem}.txt"))
            )
            .unwrap(),
            plain
        );
    }
}
