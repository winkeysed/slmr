//! Состояние плеера и прикладные операции. Здесь живут очередь, текущий трек,
//! тексты, настройки, библиотека и связь с аудио-движком; WebView только
//! отображает снимки состояния и отправляет команды.

use crate::audio::{decode_audio_file, probe_duration_ms, AudioEngine};
use crate::covers::{self, CoverQuery};
use crate::dsp::{waveform_bytes, FxParams, SpectrumAnalyzer};
use crate::library::{
    track_info_from_file_name, CoverState, ImportCandidate, ImportTrackInput, Library,
    LibraryEntry, LibrarySnapshot,
};
use crate::lyrics::{
    active_line as compute_active_line, fetch_online, lyric_seek_ms, parse_lyrics_document,
    path_stem, LyricsDocument, LyricsSnapshot,
};
use crate::settings::{Settings, SettingsPatch, SettingsStore, SPEED_NORMAL};
use serde::Serialize;
use slmm_net::{HttpClient, HttpSettings, ReqwestTransport};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

const MAX_METADATA_CHARS: usize = 200;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackView {
    pub id: String,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub format: String,
    pub duration_ms: Option<u64>,
    pub error: bool,
    pub lyrics_synced: Option<bool>,
    pub lyrics_source: Option<String>,
    pub cover_path: Option<String>,
    pub cover_modified: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub revision: u64,
    pub settings: Settings,
    pub muted: bool,
    pub tracks: Vec<TrackView>,
    pub current_id: Option<String>,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub lyrics: Option<LyricsSnapshot>,
    pub finding_lyrics: bool,
    /// Файл текущего трека ещё декодируется.
    pub loading: bool,
    pub total_duration_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub revision: u64,
    pub current_id: Option<String>,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub playing: bool,
    pub loading: bool,
    pub active_line: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualizerFrame {
    pub spectrum: Vec<u8>,
    pub waveform: Vec<u8>,
}

struct Track {
    id: String,
    path: String,
    title: String,
    artist: String,
    format: String,
    duration_ms: Option<u64>,
    error: bool,
    lyrics: Option<LyricsDocument>,
    cover: Option<LibraryEntry>,
    lyrics_requested: bool,
    cover_requested: bool,
}

/// Текущая загрузка: Play/Pause во время декодирования меняют только намерение.
struct PendingLoad {
    play: bool,
}

struct LoadJob {
    generation: u64,
    track_id: String,
    track_path: String,
    library: Library,
}

struct AppInner {
    library: Library,
    settings_store: SettingsStore,
    covers: CoverState,
    tracks: Vec<Track>,
    current_id: Option<String>,
    next_track_id: u64,
    muted: bool,
    finding_lyrics: bool,
    lyric_request_generation: u64,
    revision: u64,
    rng_state: u64,
    analyzer: SpectrumAnalyzer,
    load_generation: u64,
    pending_load: Option<PendingLoad>,
}

#[derive(Clone)]
enum FetchJob {
    Lyrics {
        track_id: String,
        track_path: String,
        title: String,
        artist: String,
        duration_ms: u64,
    },
    Cover {
        track_id: String,
        track_path: String,
        title: String,
        artist: String,
    },
}

#[derive(Clone)]
pub struct AppService {
    inner: Arc<Mutex<AppInner>>,
    audio: AudioEngine,
    /// Не больше одного декодирования сразу: быстрые переключения не копят память.
    decode_gate: Arc<Mutex<()>>,
    handle: Option<tauri::AppHandle>,
    auto_fetch: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn extension_upper(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase())
        .filter(|extension| !extension.is_empty())
        .unwrap_or_else(|| "AUDIO".to_owned())
}

fn read_lyrics_from_library(library: &Library, track_path: &str) -> Option<LyricsDocument> {
    let (entry, contents) = library.read_lyrics_entry(track_path).ok().flatten()?;
    Some(parse_lyrics_document(&contents, &entry.name))
}

fn build_track(library: &Library, entry: &LibraryEntry, id: String) -> Track {
    let (title, artist) = track_info_from_file_name(&entry.name);
    let title = if title.trim().is_empty() {
        entry.name.clone()
    } else {
        title
    };
    let duration_ms = library
        .audio_file_path(&entry.path)
        .ok()
        .and_then(|path| probe_duration_ms(&path));
    let lyrics = read_lyrics_from_library(library, &entry.path);
    let cover = library.find_cover_entry(&entry.path).ok().flatten();
    Track {
        id,
        path: entry.path.clone(),
        title,
        artist,
        format: extension_upper(&entry.name),
        duration_ms,
        error: false,
        lyrics,
        cover,
        lyrics_requested: false,
        cover_requested: false,
    }
}

fn refresh_existing_track(library: &Library, track: &mut Track, entry: &LibraryEntry) {
    let (title, artist) = track_info_from_file_name(&entry.name);
    track.title = if title.trim().is_empty() {
        entry.name.clone()
    } else {
        title
    };
    track.artist = artist;
    track.format = extension_upper(&entry.name);
    if track.duration_ms.is_none() {
        track.duration_ms = library
            .audio_file_path(&entry.path)
            .ok()
            .and_then(|path| probe_duration_ms(&path));
    }
    if track.lyrics.is_none() {
        track.lyrics = read_lyrics_from_library(library, &entry.path);
    }
    if track.cover.is_none() {
        track.cover = library.find_cover_entry(&entry.path).ok().flatten();
    }
}

/// Проверяет отредактированные пользователем метаданные до импорта.
pub(crate) fn validate_track_metadata(track: &ImportTrackInput) -> Result<(), String> {
    if track.source_path.trim().is_empty() {
        return Err("Не указан путь к аудиофайлу".to_owned());
    }
    if track.title.chars().count() > MAX_METADATA_CHARS {
        return Err("Название трека слишком длинное".to_owned());
    }
    if track.artist.chars().count() > MAX_METADATA_CHARS {
        return Err("Имя исполнителя слишком длинное".to_owned());
    }
    if track.title.contains('\0') || track.artist.contains('\0') {
        return Err("Метаданные содержат недопустимый символ".to_owned());
    }
    Ok(())
}

impl AppService {
    pub fn managed(handle: tauri::AppHandle) -> Result<Self, String> {
        let library = Library::managed().map_err(|error| error.to_string())?;
        let settings = SettingsStore::managed();
        let service = Self::with_parts(library, settings, Some(handle), true);
        let job = service.merge_library()?;
        service.audio.start_device();
        // Первый трек декодируется в фоне и не задерживает появление окна.
        let loader = service.clone();
        std::thread::spawn(move || {
            loader.run_load(job);
            loader.emit_state();
        });
        Ok(service)
    }

    pub(crate) fn with_parts(
        library: Library,
        settings: SettingsStore,
        handle: Option<tauri::AppHandle>,
        auto_fetch: bool,
    ) -> Self {
        let rng_state = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15)
            | 1;
        let service = Self {
            inner: Arc::new(Mutex::new(AppInner {
                library,
                settings_store: settings,
                covers: CoverState::default(),
                tracks: Vec::new(),
                current_id: None,
                next_track_id: 1,
                muted: false,
                finding_lyrics: false,
                lyric_request_generation: 0,
                revision: 0,
                rng_state,
                analyzer: SpectrumAnalyzer::default(),
                load_generation: 0,
                pending_load: None,
            })),
            audio: AudioEngine::new(),
            decode_gate: Arc::new(Mutex::new(())),
            handle,
            auto_fetch,
        };
        {
            let inner = lock(&service.inner);
            service.sync_audio_settings(&inner);
        }
        service
    }

    fn sync_audio_settings(&self, inner: &AppInner) {
        let settings = inner.settings_store.settings();
        self.audio.set_speed(settings.speed);
        self.audio.set_playback_transition(settings.playback_transition);
        self.audio.set_output(
            settings.volume,
            inner.muted,
            FxParams::from_settings(&settings.fx),
        );
    }

    fn save_settings(&self, inner: &AppInner) -> Result<(), String> {
        inner
            .settings_store
            .save()
            .map_err(|error| format!("Не удалось сохранить настройки: {error}"))
    }

    fn next_random_below(inner: &mut AppInner, bound: usize) -> usize {
        // xorshift64*: достаточно для перемешивания очереди без лишних зависимостей.
        let mut state = inner.rng_state;
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        inner.rng_state = state;
        let value = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (value as usize) % bound.max(1)
    }

    fn build_snapshot(&self, inner: &AppInner) -> PlayerSnapshot {
        let settings = inner.settings_store.settings().clone();
        let tracks = inner
            .tracks
            .iter()
            .map(|track| TrackView {
                id: track.id.clone(),
                path: track.path.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                format: track.format.clone(),
                duration_ms: track.duration_ms,
                error: track.error,
                lyrics_synced: track.lyrics.as_ref().map(|lyrics| lyrics.synced),
                lyrics_source: track.lyrics.as_ref().map(|lyrics| lyrics.source.clone()),
                cover_path: track.cover.as_ref().map(|cover| cover.path.clone()),
                cover_modified: track.cover.as_ref().map(|cover| cover.last_modified),
            })
            .collect();
        let total_duration_ms = inner
            .tracks
            .iter()
            .filter_map(|track| track.duration_ms)
            .fold(0u64, u64::saturating_add);
        let position_ms = self.audio.position_ms();
        let current = inner
            .current_id
            .as_ref()
            .and_then(|id| inner.tracks.iter().find(|track| &track.id == id));
        let duration_ms = self
            .audio
            .duration_ms()
            .or_else(|| current.and_then(|track| track.duration_ms));
        let lyrics = current.and_then(|track| {
            let offset_ms = settings.offset_for(&path_stem(&track.path));
            track
                .lyrics
                .as_ref()
                .map(|document| document.snapshot(offset_ms, position_ms as i64))
        });
        PlayerSnapshot {
            revision: inner.revision,
            settings,
            muted: inner.muted,
            tracks,
            current_id: inner.current_id.clone(),
            playing: self.playing_locked(inner),
            position_ms,
            duration_ms,
            lyrics,
            finding_lyrics: inner.finding_lyrics,
            loading: inner.pending_load.is_some(),
            total_duration_ms,
        }
    }

    fn build_progress(&self, inner: &AppInner) -> ProgressEvent {
        let position_ms = self.audio.position_ms();
        let current = inner
            .current_id
            .as_ref()
            .and_then(|id| inner.tracks.iter().find(|track| &track.id == id));
        let active_line = current.and_then(|track| {
            let offset_ms = inner
                .settings_store
                .settings()
                .offset_for(&path_stem(&track.path));
            track
                .lyrics
                .as_ref()
                .and_then(|document| compute_active_line(document, position_ms as i64, offset_ms))
        });
        ProgressEvent {
            revision: inner.revision,
            current_id: inner.current_id.clone(),
            position_ms,
            duration_ms: self
                .audio
                .duration_ms()
                .or_else(|| current.and_then(|track| track.duration_ms)),
            playing: self.playing_locked(inner),
            loading: inner.pending_load.is_some(),
            active_line,
        }
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        let inner = lock(&self.inner);
        self.build_snapshot(&inner)
    }

    pub fn progress(&self) -> ProgressEvent {
        let inner = lock(&self.inner);
        self.build_progress(&inner)
    }

    pub fn emit_state(&self) {
        let snapshot = self.snapshot();
        if let Some(handle) = &self.handle {
            let _ = handle.emit("player-state", &snapshot);
        }
    }

    fn emit_progress(&self) {
        let progress = self.progress();
        if let Some(handle) = &self.handle {
            let _ = handle.emit("player-progress", &progress);
        }
    }

    fn visualizer_enabled(&self) -> bool {
        lock(&self.inner).settings_store.settings().visualizer_mode != "off"
    }

    pub fn visualizer_frame(&self) -> VisualizerFrame {
        let mut inner = lock(&self.inner);
        let samples = self.audio.visualizer_samples();
        let spectrum = inner.analyzer.analyze(&samples);
        let waveform = waveform_bytes(&samples);
        VisualizerFrame { spectrum, waveform }
    }

    fn playing_locked(&self, inner: &AppInner) -> bool {
        match &inner.pending_load {
            Some(pending) => pending.play,
            None => self.audio.is_playing(),
        }
    }

    fn cancel_load_locked(&self, inner: &mut AppInner) {
        inner.load_generation = inner.load_generation.wrapping_add(1);
        inner.pending_load = None;
        self.audio.load(None, false);
    }

    /// Останавливает прежний трек и готовит загрузку нового. Само декодирование
    /// выполняет `run_load`, уже без блокировки состояния.
    fn begin_load_locked(
        &self,
        inner: &mut AppInner,
        index: usize,
        play: bool,
    ) -> Option<LoadJob> {
        self.cancel_load_locked(inner);
        let library = inner.library.clone();
        let generation = inner.load_generation;
        let track = inner.tracks.get_mut(index)?;
        track.error = false;
        let job = LoadJob {
            generation,
            track_id: track.id.clone(),
            track_path: track.path.clone(),
            library,
        };
        inner.pending_load = Some(PendingLoad { play });
        Some(job)
    }

    fn run_load(&self, job: Option<LoadJob>) {
        let Some(job) = job else {
            return;
        };
        // Интерфейс переключается сразу, не дожидаясь декодирования.
        self.emit_state();
        let _gate = lock(&self.decode_gate);
        if lock(&self.inner).load_generation != job.generation {
            return;
        }
        let result = job
            .library
            .audio_file_path(&job.track_path)
            .map_err(|error| error.to_string())
            .and_then(|path| decode_audio_file(&path));

        let mut inner = lock(&self.inner);
        if inner.load_generation != job.generation {
            return;
        }
        let play = inner.pending_load.take().is_some_and(|pending| pending.play);
        self.sync_audio_settings(&inner);
        let track = inner
            .tracks
            .iter_mut()
            .find(|track| track.id == job.track_id);
        match result {
            Ok(audio) => {
                if let Some(track) = track {
                    track.duration_ms = Some(audio.duration_ms());
                    track.error = false;
                }
                self.audio.load(Some(Arc::new(audio)), play);
            }
            Err(_) => {
                if let Some(track) = track {
                    track.error = true;
                }
                self.audio.load(None, false);
            }
        }
        inner.revision = inner.revision.wrapping_add(1);
    }

    fn set_playing_locked(&self, inner: &mut AppInner, playing: bool) -> Option<LoadJob> {
        inner.revision = inner.revision.wrapping_add(1);
        if let Some(pending) = inner.pending_load.as_mut() {
            pending.play = playing;
            return None;
        }
        if !playing || self.audio.duration_ms().is_some() {
            self.audio.set_playing(playing);
            return None;
        }
        // Прошлая загрузка не удалась: Play пробует открыть файл ещё раз.
        let index = inner
            .current_id
            .as_ref()
            .and_then(|id| inner.tracks.iter().position(|track| &track.id == id))?;
        self.begin_load_locked(inner, index, true)
    }

    fn select_index_locked(
        &self,
        inner: &mut AppInner,
        index: usize,
        should_play: bool,
    ) -> Option<LoadJob> {
        let id = inner.tracks.get(index)?.id.clone();
        inner.lyric_request_generation = inner.lyric_request_generation.wrapping_add(1);
        inner.finding_lyrics = false;
        inner.current_id = Some(id);
        inner.revision = inner.revision.wrapping_add(1);
        self.begin_load_locked(inner, index, should_play)
    }

    fn collect_fetch_jobs(&self, inner: &mut AppInner) -> Vec<FetchJob> {
        if !self.auto_fetch {
            return Vec::new();
        }
        let mut jobs = Vec::new();
        for track in &mut inner.tracks {
            if track.lyrics.is_none() && !track.lyrics_requested {
                track.lyrics_requested = true;
                jobs.push(FetchJob::Lyrics {
                    track_id: track.id.clone(),
                    track_path: track.path.clone(),
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    duration_ms: track.duration_ms.unwrap_or(0),
                });
            }
            if track.cover.is_none() && !track.cover_requested {
                track.cover_requested = true;
                jobs.push(FetchJob::Cover {
                    track_id: track.id.clone(),
                    track_path: track.path.clone(),
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                });
            }
        }
        jobs
    }

    /// Перечитывает библиотеку и сливает её с текущей очередью, сохраняя
    /// состояние уже добавленных треков.
    pub fn refresh_library(&self) -> Result<(), String> {
        let job = self.merge_library()?;
        self.run_load(job);
        self.emit_state();
        Ok(())
    }

    fn merge_library(&self) -> Result<Option<LoadJob>, String> {
        let (jobs, load) = {
            let mut inner = lock(&self.inner);
            let snapshot: LibrarySnapshot = inner
                .library
                .snapshot()
                .map_err(|error| error.to_string())?;
            let audio_entries: Vec<LibraryEntry> = snapshot
                .files
                .into_iter()
                .filter(|entry| entry.kind == "audio")
                .collect();
            let available: HashSet<String> = audio_entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
            let entry_by_path: HashMap<String, LibraryEntry> = audio_entries
                .iter()
                .cloned()
                .map(|entry| (entry.path.clone(), entry))
                .collect();

            let old_tracks = std::mem::take(&mut inner.tracks);
            let old_current = inner.current_id.clone();
            let old_current_index = old_current
                .as_ref()
                .and_then(|id| old_tracks.iter().position(|track| &track.id == id));
            let library = inner.library.clone();

            let mut merged = Vec::with_capacity(audio_entries.len());
            let mut seen = HashSet::new();
            for mut track in old_tracks {
                if available.contains(&track.path) {
                    if let Some(entry) = entry_by_path.get(&track.path) {
                        refresh_existing_track(&library, &mut track, entry);
                    }
                    seen.insert(track.path.clone());
                    merged.push(track);
                }
            }
            for entry in &audio_entries {
                if seen.contains(&entry.path) {
                    continue;
                }
                let id = format!("track-{}", inner.next_track_id);
                inner.next_track_id = inner.next_track_id.wrapping_add(1);
                merged.push(build_track(&library, entry, id));
            }
            inner.tracks = merged;

            let current_still_exists = inner
                .current_id
                .as_ref()
                .is_some_and(|id| inner.tracks.iter().any(|track| &track.id == id));
            let mut load = None;
            if !current_still_exists {
                inner.current_id = None;
                inner.lyric_request_generation = inner.lyric_request_generation.wrapping_add(1);
                inner.finding_lyrics = false;
                self.cancel_load_locked(&mut inner);
                if !inner.tracks.is_empty() {
                    let index = old_current_index
                        .unwrap_or(0)
                        .min(inner.tracks.len().saturating_sub(1));
                    let id = inner.tracks[index].id.clone();
                    inner.current_id = Some(id);
                    load = self.begin_load_locked(&mut inner, index, false);
                }
            }
            inner.revision = inner.revision.wrapping_add(1);
            (self.collect_fetch_jobs(&mut inner), load)
        };
        self.spawn_fetch_jobs(jobs);
        Ok(load)
    }

    fn spawn_fetch_jobs(&self, jobs: Vec<FetchJob>) {
        // Тексты и обложки идут двумя последовательными очередями: большая
        // библиотека не создаёт сотни потоков и одновременных запросов.
        let (lyrics, covers): (Vec<_>, Vec<_>) = jobs
            .into_iter()
            .partition(|job| matches!(job, FetchJob::Lyrics { .. }));
        for queue in [lyrics, covers] {
            if queue.is_empty() {
                continue;
            }
            let service = self.clone();
            std::thread::spawn(move || {
                for job in queue {
                    service.run_fetch_job(job);
                }
            });
        }
    }

    fn run_fetch_job(&self, job: FetchJob) {
        match job {
            FetchJob::Lyrics {
                track_id,
                track_path,
                title,
                artist,
                duration_ms,
            } => {
                let Ok(document) = fetch_online(&title, &artist, duration_ms) else {
                    return;
                };
                let library = {
                    let inner = lock(&self.inner);
                    let Some(track) = inner
                        .tracks
                        .iter()
                        .find(|track| track.id == track_id)
                    else {
                        return;
                    };
                    if track.lyrics.is_some() {
                        return;
                    }
                    inner.library.clone()
                };
                let Ok(entry) = library.write_sidecar(&track_path, &document.raw, document.synced)
                else {
                    return;
                };
                let changed = {
                    let mut inner = lock(&self.inner);
                    if let Some(track) = inner
                        .tracks
                        .iter_mut()
                        .find(|track| track.id == track_id && track.path == track_path)
                    {
                        if track.lyrics.is_none() {
                            let mut document = document;
                            document.source = entry.name;
                            track.lyrics = Some(document);
                            inner.revision = inner.revision.wrapping_add(1);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    self.emit_state();
                }
            }
            FetchJob::Cover {
                track_id,
                track_path,
                title,
                artist,
            } => {
                let library = {
                    let inner = lock(&self.inner);
                    let Some(track) = inner
                        .tracks
                        .iter()
                        .find(|track| track.id == track_id)
                    else {
                        return;
                    };
                    if track.cover.is_some() {
                        return;
                    }
                    (inner.library.clone(), inner.covers.clone())
                };
                let (library, covers) = library;
                if covers.is_user_chosen(&track_path).unwrap_or(true) {
                    return;
                }
                let Ok(mut transport) = ReqwestTransport::new() else {
                    return;
                };
                let settings = HttpSettings {
                    retries: 1,
                    request_budget_ms: 15_000,
                    ..HttpSettings::default()
                };
                let mut client = HttpClient::new(&mut transport, settings);
                let query = CoverQuery { title, artist };
                let Ok(image) = covers::fetch(&mut client, &query) else {
                    return;
                };
                let Ok(entry) =
                    covers.write_fetched_cover(&library, &track_path, &image.bytes, image.extension)
                else {
                    return;
                };
                let changed = {
                    let mut inner = lock(&self.inner);
                    if let Some(track) = inner
                        .tracks
                        .iter_mut()
                        .find(|track| track.id == track_id && track.path == track_path)
                    {
                        if track.cover.is_none() {
                            track.cover = Some(entry);
                            inner.revision = inner.revision.wrapping_add(1);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    self.emit_state();
                }
            }
        }
    }

    pub fn inspect_paths(&self, paths: Vec<String>) -> Result<Vec<ImportCandidate>, String> {
        let library = {
            let inner = lock(&self.inner);
            inner.library.clone()
        };
        library.inspect(paths).map_err(|error| error.to_string())
    }

    pub fn import_tracks(&self, tracks: Vec<ImportTrackInput>) -> Result<PlayerSnapshot, String> {
        let mut cleaned = Vec::with_capacity(tracks.len());
        for mut track in tracks {
            validate_track_metadata(&track)?;
            track.title = track.title.trim().to_owned();
            track.artist = track.artist.trim().to_owned();
            cleaned.push(track);
        }
        let library = {
            let inner = lock(&self.inner);
            inner.library.clone()
        };
        library.import(cleaned).map_err(|error| error.to_string())?;
        self.refresh_library()?;
        Ok(self.snapshot())
    }

    pub fn select_track(&self, id: &str, should_play: bool) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let index = inner
            .tracks
            .iter()
            .position(|track| track.id == id)
            .ok_or_else(|| "Трек не найден в очереди".to_owned())?;
        let job = if inner.current_id.as_deref() != Some(id) {
            self.select_index_locked(&mut inner, index, should_play)
        } else if should_play {
            self.set_playing_locked(&mut inner, true)
        } else {
            None
        };
        drop(inner);
        self.run_load(job);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn play(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        if inner.tracks.is_empty() {
            return Err("Сначала добавьте музыку".to_owned());
        }
        let job = if inner.current_id.is_none() {
            self.select_index_locked(&mut inner, 0, true)
        } else {
            self.set_playing_locked(&mut inner, true)
        };
        drop(inner);
        self.run_load(job);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn pause(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        self.set_playing_locked(&mut inner, false);
        drop(inner);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn toggle_play(&self) -> Result<PlayerSnapshot, String> {
        let playing = self.playing_locked(&lock(&self.inner));
        if playing {
            self.pause()
        } else {
            self.play()
        }
    }

    pub fn next_track(&self, manual: bool) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        if inner.tracks.is_empty() {
            return Ok(self.build_snapshot(&inner));
        }
        let len = inner.tracks.len();
        let current_index = inner
            .current_id
            .as_ref()
            .and_then(|id| inner.tracks.iter().position(|track| &track.id == id));
        let mut next_index = if inner.settings_store.settings().shuffle && len > 1 {
            let current = current_index.unwrap_or(0);
            loop {
                let candidate = Self::next_random_below(&mut inner, len);
                if candidate != current {
                    break candidate;
                }
            }
        } else {
            current_index.unwrap_or(0) + 1
        };
        if next_index >= len {
            if inner.settings_store.settings().repeat == "all" || manual {
                next_index = 0;
            } else {
                self.set_playing_locked(&mut inner, false);
                drop(inner);
                self.emit_state();
                self.emit_progress();
                return Ok(self.snapshot());
            }
        }
        let job = self.select_index_locked(&mut inner, next_index, true);
        drop(inner);
        self.run_load(job);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn previous_track(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        if inner.tracks.is_empty() {
            return Ok(self.build_snapshot(&inner));
        }
        if self.audio.position_ms() > 3_000 {
            self.audio.seek_ms(0);
            drop(inner);
            self.emit_progress();
            return Ok(self.snapshot());
        }
        let len = inner.tracks.len();
        let current_index = inner
            .current_id
            .as_ref()
            .and_then(|id| inner.tracks.iter().position(|track| &track.id == id))
            .unwrap_or(0);
        let previous_index = (current_index + len - 1) % len;
        let job = self.select_index_locked(&mut inner, previous_index, true);
        drop(inner);
        self.run_load(job);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn remove_track(&self, id: &str) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let Some(index) = inner.tracks.iter().position(|track| track.id == id) else {
            return Ok(self.build_snapshot(&inner));
        };
        inner.tracks.remove(index);
        let was_current = inner.current_id.as_deref() == Some(id);
        let mut job = None;
        if was_current {
            inner.current_id = None;
            inner.lyric_request_generation = inner.lyric_request_generation.wrapping_add(1);
            inner.finding_lyrics = false;
            self.cancel_load_locked(&mut inner);
            if !inner.tracks.is_empty() {
                let next_index = index.min(inner.tracks.len() - 1);
                job = self.select_index_locked(&mut inner, next_index, false);
            }
        }
        inner.revision = inner.revision.wrapping_add(1);
        drop(inner);
        self.run_load(job);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn clear_queue(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.tracks.clear();
        inner.current_id = None;
        inner.lyric_request_generation = inner.lyric_request_generation.wrapping_add(1);
        inner.finding_lyrics = false;
        self.cancel_load_locked(&mut inner);
        inner.revision = inner.revision.wrapping_add(1);
        drop(inner);
        self.emit_state();
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn seek_ms(&self, position_ms: u64) -> Result<PlayerSnapshot, String> {
        let inner = lock(&self.inner);
        if inner.current_id.is_some() {
            self.audio.seek_ms(position_ms);
        }
        drop(inner);
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn seek_by(&self, delta_ms: i64) -> Result<PlayerSnapshot, String> {
        let inner = lock(&self.inner);
        if inner.current_id.is_none() {
            return Ok(self.build_snapshot(&inner));
        }
        let Some(duration) = self.audio.duration_ms() else {
            return Ok(self.build_snapshot(&inner));
        };
        let position = self.audio.position_ms() as i64;
        let target = position.saturating_add(delta_ms).clamp(0, duration as i64) as u64;
        self.audio.seek_ms(target);
        drop(inner);
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn seek_lyric(&self, index: usize) -> Result<PlayerSnapshot, String> {
        let inner = lock(&self.inner);
        let position = inner.current_id.as_ref().and_then(|id| {
            let track = inner.tracks.iter().find(|track| &track.id == id)?;
            let document = track.lyrics.as_ref()?;
            let offset = inner
                .settings_store
                .settings()
                .offset_for(&path_stem(&track.path));
            lyric_seek_ms(document, index, offset)
        });
        if let Some(position_ms) = position {
            self.audio.seek_ms(position_ms);
        }
        drop(inner);
        self.emit_progress();
        Ok(self.snapshot())
    }

    pub fn set_volume(&self, volume: f32) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.8
        };
        inner.settings_store.settings_mut().volume = volume;
        inner.muted = volume <= 0.0;
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn toggle_mute(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        if inner.settings_store.settings().volume <= 0.0 {
            inner.settings_store.settings_mut().volume = 0.8;
            inner.muted = false;
        } else {
            inner.muted = !inner.muted;
        }
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn patch_settings(&self, patch: SettingsPatch) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let muted = inner.settings_store.settings_mut().apply_patch(patch);
        if let Some(muted) = muted {
            inner.muted = muted;
        }
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn toggle_fx(&self, key: &str) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.settings_store.settings_mut().toggle_fx(key)?;
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn reset_fx(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.settings_store.settings_mut().reset_fx();
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn toggle_slowed_reverb(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.settings_store.settings_mut().toggle_slowed_reverb();
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn toggle_speed(&self, speed: f32) -> Result<PlayerSnapshot, String> {
        let target = if (speed - 1.25).abs() < 0.001 {
            1.25
        } else if (speed - 0.8).abs() < 0.001 {
            0.8
        } else {
            SPEED_NORMAL
        };
        let mut inner = lock(&self.inner);
        let settings = inner.settings_store.settings_mut();
        settings.speed = if (settings.speed - target).abs() < 0.001 {
            SPEED_NORMAL
        } else {
            target
        };
        settings.sanitize();
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        self.sync_audio_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn toggle_shuffle(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let settings = inner.settings_store.settings_mut();
        settings.shuffle = !settings.shuffle;
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn cycle_repeat(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.settings_store.settings_mut().cycle_repeat();
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn set_visualizer_mode(&self, mode: String) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        inner.settings_store.settings_mut().visualizer_mode = mode;
        inner.settings_store.settings_mut().sanitize();
        inner.revision = inner.revision.wrapping_add(1);
        let save = self.save_settings(&inner);
        drop(inner);
        self.emit_state();
        save?;
        Ok(self.snapshot())
    }

    pub fn adjust_lyric_offset(&self, delta_ms: i64) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let key = inner.current_id.as_ref().and_then(|id| {
            inner
                .tracks
                .iter()
                .find(|track| &track.id == id)
                .map(|track| path_stem(&track.path))
        });
        if let Some(key) = key {
            inner
                .settings_store
                .settings_mut()
                .adjust_offset(&key, delta_ms);
            inner.revision = inner.revision.wrapping_add(1);
            let save = self.save_settings(&inner);
            drop(inner);
            self.emit_state();
            self.emit_progress();
            save?;
            return Ok(self.snapshot());
        }
        drop(inner);
        Ok(self.snapshot())
    }

    pub fn reset_lyric_offset(&self) -> Result<PlayerSnapshot, String> {
        let mut inner = lock(&self.inner);
        let key = inner.current_id.as_ref().and_then(|id| {
            inner
                .tracks
                .iter()
                .find(|track| &track.id == id)
                .map(|track| path_stem(&track.path))
        });
        if let Some(key) = key {
            inner.settings_store.settings_mut().reset_offset(&key);
            inner.revision = inner.revision.wrapping_add(1);
            let save = self.save_settings(&inner);
            drop(inner);
            self.emit_state();
            self.emit_progress();
            save?;
            return Ok(self.snapshot());
        }
        drop(inner);
        Ok(self.snapshot())
    }

    pub fn find_lyrics_current(&self) -> Result<PlayerSnapshot, String> {
        let query = {
            let mut inner = lock(&self.inner);
            if inner.finding_lyrics {
                return Ok(self.build_snapshot(&inner));
            }
            let Some(current_id) = inner.current_id.clone() else {
                return Err("Нет активного трека".to_owned());
            };
            let Some(track) = inner.tracks.iter().find(|track| track.id == current_id) else {
                return Err("Нет активного трека".to_owned());
            };
            let path = track.path.clone();
            let title = track.title.clone();
            let artist = track.artist.clone();
            let duration_ms = track.duration_ms.unwrap_or(0);
            inner.finding_lyrics = true;
            inner.revision = inner.revision.wrapping_add(1);
            let generation = inner.lyric_request_generation;
            (current_id, path, title, artist, duration_ms, generation)
        };
        self.emit_state();
        let (track_id, track_path, title, artist, duration_ms, generation) = query;
        let fetched = fetch_online(&title, &artist, duration_ms);
        match fetched {
            Ok(mut document) => {
                let mut inner = lock(&self.inner);
                inner.finding_lyrics = false;
                if inner.lyric_request_generation != generation
                    || inner.current_id.as_deref() != Some(track_id.as_str())
                {
                    inner.revision = inner.revision.wrapping_add(1);
                    drop(inner);
                    self.emit_state();
                    return Ok(self.snapshot());
                }
                let library = inner.library.clone();
                match library.write_sidecar(&track_path, &document.raw, document.synced) {
                    Ok(entry) => {
                        document.source = entry.name;
                        if let Some(track) = inner
                            .tracks
                            .iter_mut()
                            .find(|track| track.id == track_id && track.path == track_path)
                        {
                            track.lyrics = Some(document);
                        }
                        inner.revision = inner.revision.wrapping_add(1);
                        drop(inner);
                        self.emit_state();
                        Ok(self.snapshot())
                    }
                    Err(error) => {
                        inner.revision = inner.revision.wrapping_add(1);
                        drop(inner);
                        self.emit_state();
                        Err(error.to_string())
                    }
                }
            }
            Err(error) => {
                let mut inner = lock(&self.inner);
                inner.finding_lyrics = false;
                inner.revision = inner.revision.wrapping_add(1);
                drop(inner);
                self.emit_state();
                Err(error)
            }
        }
    }

    pub fn attach_cover(
        &self,
        track_id: &str,
        source_path: &str,
    ) -> Result<PlayerSnapshot, String> {
        let (library, covers, track_path) = {
            let inner = lock(&self.inner);
            let track = inner
                .tracks
                .iter()
                .find(|track| track.id == track_id)
                .ok_or_else(|| "Трек не найден в очереди".to_owned())?;
            (
                inner.library.clone(),
                inner.covers.clone(),
                track.path.clone(),
            )
        };
        let entry = covers
            .attach_user_cover(&library, source_path, &track_path)
            .map_err(|error| error.to_string())?;
        {
            let mut inner = lock(&self.inner);
            if let Some(track) = inner.tracks.iter_mut().find(|track| track.id == track_id) {
                track.cover = Some(entry);
                track.cover_requested = true;
                inner.revision = inner.revision.wrapping_add(1);
            }
        }
        self.emit_state();
        Ok(self.snapshot())
    }

    pub fn attach_lyrics(
        &self,
        track_id: &str,
        source_path: &str,
    ) -> Result<PlayerSnapshot, String> {
        let (library, track_path) = {
            let inner = lock(&self.inner);
            let track = inner
                .tracks
                .iter()
                .find(|track| track.id == track_id)
                .ok_or_else(|| "Трек не найден в очереди".to_owned())?;
            (inner.library.clone(), track.path.clone())
        };
        let entry = library
            .attach_sidecar(source_path, &track_path)
            .map_err(|error| error.to_string())?;
        let contents = library
            .read(&entry.path)
            .map_err(|error| error.to_string())?;
        let text = String::from_utf8_lossy(&contents).into_owned();
        let document = parse_lyrics_document(&text, &entry.name);
        {
            let mut inner = lock(&self.inner);
            if let Some(track) = inner
                .tracks
                .iter_mut()
                .find(|track| track.id == track_id && track.path == track_path)
            {
                track.lyrics = Some(document);
                track.lyrics_requested = true;
                inner.revision = inner.revision.wrapping_add(1);
            }
        }
        self.emit_state();
        Ok(self.snapshot())
    }

    /// Часы плеера: продвигает позицию без аудиоустройства и обрабатывает
    /// окончание трека (повтор, авто-переход, остановка в конце очереди).
    pub fn tick(&self, elapsed: Duration) {
        let (state_changed, job) = {
            let mut inner = lock(&self.inner);
            let mut job = None;
            self.audio.advance_without_device(elapsed);
            let mut state_changed = false;
            if self.audio.is_finished() {
                self.audio.clear_finished();
                let repeat = inner.settings_store.settings().repeat.clone();
                if repeat == "one" {
                    self.audio.seek_ms(0);
                    self.audio.set_playing(true);
                    state_changed = true;
                } else {
                    let len = inner.tracks.len();
                    let current_index = inner
                        .current_id
                        .as_ref()
                        .and_then(|id| inner.tracks.iter().position(|track| &track.id == id));
                    if let Some(current_index) = current_index {
                        let shuffle = inner.settings_store.settings().shuffle;
                        let mut next = if shuffle && len > 1 {
                            let mut candidate = current_index;
                            while candidate == current_index {
                                candidate = Self::next_random_below(&mut inner, len);
                            }
                            candidate
                        } else {
                            current_index + 1
                        };
                        if next >= len {
                            if repeat == "all" {
                                next = 0;
                            } else {
                                self.audio.set_playing(false);
                                state_changed = true;
                                next = usize::MAX;
                            }
                        }
                        if next != usize::MAX {
                            job = self.select_index_locked(&mut inner, next, true);
                            state_changed = true;
                        }
                    }
                }
            }
            if state_changed {
                inner.revision = inner.revision.wrapping_add(1);
            }
            (state_changed, job)
        };
        self.run_load(job);
        if state_changed {
            self.emit_state();
        }
        // После затухания один раз отправляем окончательную позицию паузы.
        let pause_progress = self.audio.take_pause_progress();
        if state_changed || self.audio.is_playing() || pause_progress {
            self.emit_progress();
        }
    }

    /// Запускает фоновый цикл: 20 Гц прогресс/переходы и ~30 Гц кадры
    /// визуализатора, пока идёт воспроизведение.
    pub fn start_background_loop(&self) {
        let ticker = self.clone();
        std::thread::spawn(move || {
            let mut last = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let now = std::time::Instant::now();
                let elapsed = now.duration_since(last);
                ticker.tick(elapsed);
                // Время декодирования следующего трека не считается проигранным.
                last = if now.elapsed() > Duration::from_millis(50) {
                    std::time::Instant::now()
                } else {
                    now
                };
            }
        });
        let visual = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(33));
            if visual.audio.is_playing() && visual.visualizer_enabled() {
                if let Some(handle) = &visual.handle {
                    let frame = visual.visualizer_frame();
                    let _ = handle.emit("player-visualizer", &frame);
                }
            }
        });
    }
}

// ---- Tauri commands ----

fn require_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Unavailable in this window".into())
    }
}

async fn run_blocking<T, F>(operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn player_get_state(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn player_refresh_library(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || {
        service.refresh_library()?;
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn player_inspect_paths(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    paths: Vec<String>,
) -> Result<Vec<ImportCandidate>, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.inspect_paths(paths)).await
}

#[tauri::command]
pub async fn player_import_tracks(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    tracks: Vec<ImportTrackInput>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.import_tracks(tracks)).await
}

#[tauri::command]
pub async fn player_select_track(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    id: String,
    play: Option<bool>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.select_track(&id, play.unwrap_or(true))).await
}

#[tauri::command]
pub async fn player_play(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.play()).await
}

#[tauri::command]
pub async fn player_pause(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.pause()).await
}

#[tauri::command]
pub async fn player_toggle_play(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_play()).await
}

#[tauri::command]
pub async fn player_next(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    manual: Option<bool>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.next_track(manual.unwrap_or(true))).await
}

#[tauri::command]
pub async fn player_previous(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.previous_track()).await
}

#[tauri::command]
pub async fn player_remove_track(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    id: String,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.remove_track(&id)).await
}

#[tauri::command]
pub async fn player_clear_queue(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.clear_queue()).await
}

#[tauri::command]
pub async fn player_seek_ms(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    position_ms: u64,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.seek_ms(position_ms)).await
}

#[tauri::command]
pub async fn player_seek_by(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    delta_ms: i64,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.seek_by(delta_ms)).await
}

#[tauri::command]
pub async fn player_seek_lyric(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    index: usize,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.seek_lyric(index)).await
}

#[tauri::command]
pub async fn player_set_volume(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    volume: f32,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.set_volume(volume)).await
}

#[tauri::command]
pub async fn player_toggle_mute(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_mute()).await
}

#[tauri::command]
pub async fn player_patch_settings(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    patch: SettingsPatch,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.patch_settings(patch)).await
}

#[tauri::command]
pub async fn player_toggle_fx(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    key: String,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_fx(&key)).await
}

#[tauri::command]
pub async fn player_reset_fx(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.reset_fx()).await
}

#[tauri::command]
pub async fn player_toggle_slowed_reverb(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_slowed_reverb()).await
}

#[tauri::command]
pub async fn player_toggle_speed(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    speed: f32,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_speed(speed)).await
}

#[tauri::command]
pub async fn player_toggle_shuffle(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.toggle_shuffle()).await
}

#[tauri::command]
pub async fn player_cycle_repeat(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.cycle_repeat()).await
}

#[tauri::command]
pub async fn player_set_visualizer_mode(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    mode: String,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.set_visualizer_mode(mode)).await
}

#[tauri::command]
pub async fn player_adjust_lyric_offset(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    delta_ms: i64,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.adjust_lyric_offset(delta_ms)).await
}

#[tauri::command]
pub async fn player_reset_lyric_offset(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.reset_lyric_offset()).await
}

#[tauri::command]
pub async fn player_find_lyrics(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.find_lyrics_current()).await
}

#[tauri::command]
pub async fn player_attach_cover(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    track_id: String,
    source_path: String,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.attach_cover(&track_id, &source_path)).await
}

#[tauri::command]
pub async fn player_attach_lyrics(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
    track_id: String,
    source_path: String,
) -> Result<PlayerSnapshot, String> {
    require_main_window(&window)?;
    let service = service.inner().clone();
    run_blocking(move || service.attach_lyrics(&track_id, &source_path)).await
}

#[tauri::command]
pub fn player_visualizer_data(
    window: tauri::WebviewWindow,
    service: tauri::State<'_, AppService>,
) -> Result<VisualizerFrame, String> {
    require_main_window(&window)?;
    Ok(service.visualizer_frame())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::FxPatch;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    struct TestEnvironment {
        root: std::path::PathBuf,
        library: Library,
        settings_path: std::path::PathBuf,
    }

    impl TestEnvironment {
        fn new(name: &str) -> Self {
            let sequence = NEXT_TEST_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "slmr-app-{name}-{}-{sequence}",
                std::process::id()
            ));
            let library = Library::at(root.join("music"));
            let settings_path = root.join("web-settings.json");
            Self {
                root,
                library,
                settings_path,
            }
        }

        fn service(&self) -> AppService {
            let settings_store = SettingsStore::load(self.settings_path.clone());
            AppService::with_parts(self.library.clone(), settings_store, None, false)
        }

        fn service_with_settings(&self) -> AppService {
            let settings_store = SettingsStore::load(self.settings_path.clone());
            let service = AppService::with_parts(self.library.clone(), settings_store, None, false);
            service.refresh_library().unwrap();
            service
        }

        fn write_file(&self, relative: &str, contents: &[u8]) {
            let path = self.library.root().join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, contents).unwrap();
        }

        fn write_wav(&self, relative: &str, seconds: f32, sample_rate: u32) {
            let frames = (sample_rate as f32 * seconds).round() as usize;
            self.write_file(relative, &wav_bytes(frames, sample_rate));
        }
    }

    impl Drop for TestEnvironment {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn wav_bytes(frames: usize, sample_rate: u32) -> Vec<u8> {
        let data_len = (frames * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.resize(44 + data_len as usize, 0);
        bytes
    }

    #[test]
    fn refresh_library_restores_tracks_lyrics_covers_and_durations() {
        let env = TestEnvironment::new("refresh");
        env.write_wav("First (Artist).wav", 0.25, 8_000);
        env.write_file("synced/First (Artist).lrc", b"[00:00.00]Hello\n[00:00.10]World\n");
        env.write_file("First (Artist).png", b"png");
        let service = env.service_with_settings();
        let snapshot = service.snapshot();
        assert_eq!(snapshot.tracks.len(), 1);
        let track = &snapshot.tracks[0];
        assert_eq!(track.title, "First");
        assert_eq!(track.artist, "Artist");
        assert_eq!(track.format, "WAV");
        assert_eq!(track.duration_ms, Some(250));
        assert_eq!(track.lyrics_synced, Some(true));
        assert_eq!(track.lyrics_source.as_deref(), Some("First (Artist).lrc"));
        assert_eq!(track.cover_path.as_deref(), Some("First (Artist).png"));
        assert_eq!(snapshot.current_id.as_deref(), Some(track.id.as_str()));
        assert!(!snapshot.playing);
        assert_eq!(snapshot.total_duration_ms, 250);
        let lyrics = snapshot.lyrics.expect("current lyrics");
        assert!(lyrics.synced);
        assert_eq!(lyrics.active_line, Some(0));
        assert_eq!(lyrics.lines.len(), 2);
    }

    #[test]
    fn playback_advances_seeks_and_handles_repeat_and_next() {
        let env = TestEnvironment::new("playback");
        env.write_wav("One (A).wav", 0.3, 8_000);
        env.write_wav("Two (B).wav", 0.3, 8_000);
        let service = env.service_with_settings();
        let initial = service.snapshot();
        assert_eq!(initial.tracks.len(), 2);
        let first_id = initial.tracks[0].id.clone();
        let second_id = initial.tracks[1].id.clone();

        let playing = service.select_track(&first_id, true).unwrap();
        assert!(playing.playing);
        service.tick(Duration::from_millis(100));
        let progress = service.progress();
        assert!((progress.position_ms as i64 - 100).abs() <= 5);
        assert_eq!(progress.current_id.as_deref(), Some(first_id.as_str()));

        service.seek_ms(250).unwrap();
        assert_eq!(service.progress().position_ms, 250);
        assert_eq!(service.seek_by(100).unwrap().position_ms, 300);

        let next = service.next_track(true).unwrap();
        assert_eq!(next.current_id.as_deref(), Some(second_id.as_str()));
        assert!(next.playing);

        service.tick(Duration::from_millis(400));
        let stopped = service.snapshot();
        assert!(!stopped.playing);
        assert_eq!(stopped.current_id.as_deref(), Some(second_id.as_str()));

        service.cycle_repeat().unwrap(); // off -> all
        service.seek_ms(290).unwrap();
        service.select_track(&second_id, true).unwrap();
        service.tick(Duration::from_millis(50));
        let wrapped = service.snapshot();
        assert_eq!(wrapped.current_id.as_deref(), Some(first_id.as_str()));
        assert!(wrapped.playing);

        service.cycle_repeat().unwrap(); // all -> one
        service.tick(Duration::from_millis(500));
        let repeated = service.snapshot();
        assert_eq!(repeated.current_id.as_deref(), Some(first_id.as_str()));
        assert!(repeated.playing);
        assert!(repeated.position_ms < 100);

        service.previous_track().unwrap(); // wraps to track two
        let previous = service.snapshot();
        assert_eq!(previous.current_id.as_deref(), Some(second_id.as_str()));
        assert!(previous.playing);
    }

    #[test]
    fn shuffle_never_picks_current_track() {
        let env = TestEnvironment::new("shuffle");
        env.write_wav("One.wav", 0.1, 8_000);
        env.write_wav("Two.wav", 0.1, 8_000);
        let service = env.service_with_settings();
        service.toggle_shuffle().unwrap();
        let mut current = service.snapshot().current_id.unwrap();
        for _ in 0..8 {
            let next = service.next_track(true).unwrap();
            let next_id = next.current_id.unwrap();
            assert_ne!(next_id, current);
            current = next_id;
        }
    }

    #[test]
    fn lyrics_offsets_and_line_seek_are_computed_in_rust() {
        let env = TestEnvironment::new("lyrics");
        env.write_wav("Song.wav", 4.0, 8_000);
        env.write_file("synced/Song.lrc", b"[00:01.00]a\n[00:02.00]b\n");
        let service = env.service_with_settings();
        service.seek_ms(2_100).unwrap();
        let snapshot = service.snapshot();
        let lyrics = snapshot.lyrics.clone().unwrap();
        assert_eq!(lyrics.active_line, Some(1));
        assert_eq!(lyrics.offset_ms, 0);

        let adjusted = service.adjust_lyric_offset(500).unwrap();
        assert_eq!(adjusted.lyrics.unwrap().offset_ms, 500);
        service.seek_ms(2_100).unwrap();
        assert_eq!(service.snapshot().lyrics.unwrap().active_line, Some(0));

        service.seek_lyric(1).unwrap();
        assert_eq!(service.progress().position_ms, 2_500);
        assert_eq!(service.snapshot().lyrics.unwrap().active_line, Some(1));

        let reset = service.reset_lyric_offset().unwrap();
        assert_eq!(reset.lyrics.unwrap().offset_ms, 0);
        let reloaded = SettingsStore::load(env.settings_path.clone());
        assert_eq!(reloaded.settings().offset_for("song"), 0);

        service.adjust_lyric_offset(-250).unwrap();
        let reloaded = SettingsStore::load(env.settings_path.clone());
        assert_eq!(reloaded.settings().offset_for("song"), -250);
    }

    #[test]
    fn settings_fx_and_sliders_persist_in_json() {
        let env = TestEnvironment::new("settings");
        let service = env.service_with_settings();
        service.toggle_fx("reverb").unwrap();
        let patched = service
            .patch_settings(SettingsPatch {
                palette: Some("mint".to_owned()),
                lyric_size: Some("large".to_owned()),
                visualizer_mode: Some("wave".to_owned()),
                fx: Some(FxPatch {
                    reverb_mix: Some(0.6),
                    bass_gain: Some(9.0),
                    ..FxPatch::default()
                }),
                ..SettingsPatch::default()
            })
            .unwrap();
        assert_eq!(patched.settings.palette, "mint");
        assert_eq!(patched.settings.visualizer_mode, "wave");
        assert!(patched.settings.fx.reverb);
        assert!((patched.settings.fx.reverb_mix - 0.6).abs() < 1e-5);
        assert!((patched.settings.fx.bass_gain - 9.0).abs() < 1e-5);

        let slowed = service.toggle_slowed_reverb().unwrap();
        assert!(slowed.settings.fx.reverb);
        assert!((slowed.settings.speed - 0.8).abs() < 1e-5);
        let reset = service.reset_fx().unwrap();
        assert!(!reset.settings.fx.reverb);
        assert!((reset.settings.speed - 0.8).abs() < 1e-5);
        let speed = service.toggle_speed(1.25).unwrap();
        assert!((speed.settings.speed - 1.25).abs() < 1e-5);
        let speed = service.toggle_speed(1.25).unwrap();
        assert!((speed.settings.speed - 1.0).abs() < 1e-5);

        let muted = service.toggle_mute().unwrap();
        assert!(muted.muted);
        let reloaded = SettingsStore::load(env.settings_path.clone());
        assert_eq!(reloaded.settings().palette, "mint");
        assert_eq!(reloaded.settings().lyric_size, "large");
        assert_eq!(reloaded.settings().visualizer_mode, "wave");
        assert!(reloaded.settings().fx.reverb == false);
        let saved = fs::read_to_string(&env.settings_path).unwrap();
        assert!(!saved.contains("muted"));
    }

    #[test]
    fn metadata_validation_and_import_use_managed_library() {
        let env = TestEnvironment::new("import");
        let source = env.root.join("source.wav");
        fs::create_dir_all(&env.root).unwrap();
        fs::write(&source, wav_bytes(1_600, 8_000)).unwrap();
        let service = env.service_with_settings();
        let bad = ImportTrackInput {
            source_path: "".to_owned(),
            title: "x".to_owned(),
            artist: String::new(),
        };
        assert!(validate_track_metadata(&bad).is_err());
        let too_long = ImportTrackInput {
            source_path: source.to_string_lossy().into_owned(),
            title: "x".repeat(201),
            artist: String::new(),
        };
        assert!(validate_track_metadata(&too_long).is_err());
        let with_nul = ImportTrackInput {
            source_path: source.to_string_lossy().into_owned(),
            title: "bad\0title".to_owned(),
            artist: String::new(),
        };
        assert!(validate_track_metadata(&with_nul).is_err());

        let track = ImportTrackInput {
            source_path: source.to_string_lossy().into_owned(),
            title: "  Edited Title  ".to_owned(),
            artist: "  Edited Artist ".to_owned(),
        };
        let imported = service.import_tracks(vec![track.clone()]).unwrap();
        assert_eq!(imported.tracks.len(), 1);
        assert_eq!(imported.tracks[0].path, "Edited Title (Edited Artist).wav");
        assert_eq!(imported.tracks[0].title, "Edited Title");
        assert_eq!(imported.tracks[0].artist, "Edited Artist");
        assert_eq!(imported.tracks[0].duration_ms, Some(200));

        let duplicate = service.import_tracks(vec![track]).unwrap();
        assert_eq!(duplicate.tracks.len(), 1);
    }

    #[test]
    fn removing_and_clearing_queue_keeps_files_on_disk() {
        let env = TestEnvironment::new("queue");
        env.write_wav("One.wav", 0.1, 8_000);
        env.write_wav("Two.wav", 0.1, 8_000);
        let service = env.service_with_settings();
        let snapshot = service.snapshot();
        let first = snapshot.tracks[0].id.clone();
        let second = snapshot.tracks[1].id.clone();
        service.select_track(&first, true).unwrap();
        let removed = service.remove_track(&first).unwrap();
        assert_eq!(removed.tracks.len(), 1);
        assert_eq!(removed.current_id.as_deref(), Some(second.as_str()));
        assert!(!removed.playing);
        assert!(env.library.root().join("One.wav").is_file());
        let cleared = service.clear_queue().unwrap();
        assert!(cleared.tracks.is_empty());
        assert_eq!(cleared.current_id, None);
        assert!(!cleared.playing);
        assert!(env.library.root().join("Two.wav").is_file());
    }

    #[test]
    fn visualizer_frame_has_expected_buffers() {
        let env = TestEnvironment::new("visualizer");
        env.write_wav("Tone.wav", 0.2, 8_000);
        let service = env.service_with_settings();
        service.select_track(&service.snapshot().tracks[0].id.clone(), true).unwrap();
        service.tick(Duration::from_millis(30));
        let frame = service.visualizer_frame();
        assert_eq!(frame.spectrum.len(), crate::dsp::SPECTRUM_BINS);
        assert_eq!(frame.waveform.len(), crate::dsp::WAVEFORM_SAMPLES);
    }

    #[test]
    fn pause_and_newer_selection_win_over_a_pending_load() {
        let env = TestEnvironment::new("pending-load");
        env.write_wav("One.wav", 0.2, 8_000);
        env.write_wav("Two.wav", 0.2, 8_000);
        let service = env.service_with_settings();

        let stale = {
            let mut inner = lock(&service.inner);
            service.select_index_locked(&mut inner, 0, true)
        };
        assert!(service.snapshot().loading);
        assert!(service.snapshot().playing);
        let current = {
            let mut inner = lock(&service.inner);
            service.select_index_locked(&mut inner, 1, true)
        };
        service.run_load(stale);
        assert!(service.snapshot().loading, "stale decode must be ignored");

        service.pause().unwrap();
        service.run_load(current);
        let snapshot = service.snapshot();
        assert!(!snapshot.loading);
        assert!(!snapshot.playing);
        assert_eq!(snapshot.current_id, Some(snapshot.tracks[1].id.clone()));
        assert_eq!(snapshot.duration_ms, Some(200));
        assert!(service.toggle_play().unwrap().playing);
    }

    #[test]
    fn broken_file_is_marked_and_play_retries_it() {
        let env = TestEnvironment::new("broken");
        env.write_file("Broken.wav", b"not audio");
        let service = env.service_with_settings();
        assert!(service.snapshot().tracks[0].error);
        let failed = service.play().unwrap();
        assert!(!failed.playing && !failed.loading && failed.tracks[0].error);
        env.write_wav("Broken.wav", 0.2, 8_000);
        let recovered = service.play().unwrap();
        assert!(recovered.playing && !recovered.tracks[0].error);
    }

    #[test]
    fn legacy_offsets_are_imported_through_the_settings_patch() {
        let env = TestEnvironment::new("legacy-offsets");
        env.write_wav("Song.wav", 0.2, 8_000);
        let service = env.service_with_settings();
        let patch: SettingsPatch =
            serde_json::from_str(r#"{"volume":0.5,"offsets":{"song":300,"far":90000}}"#).unwrap();
        service.patch_settings(patch).unwrap();
        let reloaded = SettingsStore::load(env.settings_path.clone());
        assert_eq!(reloaded.settings().offset_for("song"), 300);
        assert_eq!(reloaded.settings().offset_for("far"), 60_000);
        assert!((reloaded.settings().volume - 0.5).abs() < 1e-5);
    }
}
