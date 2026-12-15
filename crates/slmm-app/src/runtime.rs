//! Состояние запущенного плеера и главный цикл: ввод → события воркера →
//! просьбы экрана → живые папки → сохранение → кадр.
//!
//! Порт тела `main()` из `main.cpp`. Лямбды C++, захватывавшие всё по ссылке,
//! стали методами [`App`]; флаги экрана — очередью [`ScreenAction`].
//! Индексы — `Option<usize>` вместо `-1`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use slmm_audio::{PlaybackMode, Player};
use slmm_core::{
    AsciiArt, BarStyle, Config, DownloadState, LayoutMode, Lyrics, Options, Palette, Queue,
    QueueItem, RESUME_TAIL_MS, SourceKind, SourceTrack, WARP_PROXY_PORT, add_missing_local_files,
    advance_index, apply_color_override, bake_lyric_offset, cache_source_folder, clamp_art_scale,
    clamp_art_speed, clamp_visible_lyric_lines, format_lyric_offset, format_time, local_queue_item,
    lyrics_mode_name, make_palette, parse_lyrics, parse_lyrics_mode, parse_source_link,
    queue_badge, resume_position, theme_index_by_name, theme_name, to_upper_ascii,
    track_info_from_path, warp_local_proxy, write_config, write_lyrics,
};
use slmm_ui::screen::{
    AppState, PlaylistItem, RenderCache, Screen, ScreenAction, SearchHit, SourcesAction,
    SourcesForm, handle_key, render,
};
use slmm_ui::{Canvas, Terminal};

use crate::files::{
    absolute_text, file_exists, lyrics_for_track, lyrics_save_path, path_text, read_text,
    same_path, scan_music, write_file_atomic,
};
use crate::items::{
    contains_fold, item_artist, item_as_track, item_key, item_title, lyrics_offset_key, make_hit,
    open_in_shell, queue_item_from_track, same_item, service_url,
};
use crate::log::Logger;
use crate::lyrics_store::cache_file_name;
use crate::worker::{SourceEvent, SourceRequest, SourceWorker, WorkerSettings};

const FRAME_DELAY: Duration = Duration::from_millis(60);
/// Пауза между кадрами длиннее этого — компьютер спал, позицию надо синхронизировать.
const RESUME_GAP: Duration = Duration::from_millis(1500);
/// Живые папки проверяются раз в секунду: трек появляется на глазах, а диск
/// не дёргается каждый кадр.
const WATCH_INTERVAL: Duration = Duration::from_millis(1000);
/// Позиция переживает падение и закрытие окна: запись раз в 20 секунд.
const SAVE_INTERVAL: Duration = Duration::from_secs(20);
const DEMO_DURATION_MS: i64 = 275_000;
/// Очистка кэша требует второго нажатия в эти секунды.
const CLEAR_CACHE_WINDOW: Duration = Duration::from_secs(5);

/// Пути запуска, уже разрешённые из аргументов, настроек и умолчаний.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Папка программы: от неё считаются относительные пути экрана Add.
    pub base: PathBuf,
    pub config: PathBuf,
    pub art: PathBuf,
    /// Папка или один файл с музыкой.
    pub music: PathBuf,
    pub synced: PathBuf,
    /// `--lyrics` или настройка `lyrics`: перекрывает поиск по имени трека.
    pub configured_lyrics: Option<PathBuf>,
    /// Корень кэша: тексты и аудио в разных подпапках.
    pub cache_root: PathBuf,
}

impl Paths {
    pub fn lyrics_cache(&self) -> PathBuf {
        self.cache_root.join("lyrics")
    }

    pub fn audio_cache(&self) -> PathBuf {
        self.cache_root.join("audio")
    }
}

/// Чем закончилась подготовка до открытия терминала.
pub enum Start {
    Ready(Box<App>),
    /// Первый трек не открылся.
    Failed(String),
}

/// Есть ли у пункта текст. Проверяется один раз на пункт: в кадре нельзя
/// дёргать файловую систему на каждую строку очереди.
fn has_lyrics(known: &mut HashMap<String, bool>, item: &QueueItem, paths: &Paths) -> bool {
    let key = item_key(item);
    if let Some(&found) = known.get(&key) {
        return found;
    }
    let found = if item.is_local() {
        lyrics_for_track(
            Some(Path::new(&item.id)),
            paths.configured_lyrics.as_deref(),
            &paths.synced,
        )
        .is_some()
    } else {
        file_exists(
            &paths
                .lyrics_cache()
                .join(cache_file_name(&item_as_track(item))),
        )
    };
    known.insert(key, found);
    found
}

/// Отпечаток файла или папки: время изменения и размер (FNV-1a 64).
fn mix_stamp(stamp: &mut u64, path: &Path) {
    const PRIME: u64 = 1_099_511_628_211;
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    let time = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as u64);
    *stamp = (*stamp ^ time).wrapping_mul(PRIME);
    *stamp = (*stamp ^ meta.len()).wrapping_mul(PRIME);
}

pub struct App {
    options: Options,
    paths: Paths,
    logger: Logger,
    /// Живые настройки: источники, сеть и сдвиги текста меняются здесь.
    config: Config,
    /// То, что сейчас лежит в файле: запись только при отличии.
    saved: Config,
    save_enabled: bool,
    last_save: Instant,

    queue: Queue,
    /// Последний состав папки музыки.
    tracks: Vec<String>,
    music_is_folder: bool,

    worker: SourceWorker,
    /// Общий счётчик: номера не пересекаются между экранами.
    serial: u64,
    net_serial: u64,
    /// Номер запроса текста → ключ пункта.
    lyrics_jobs: HashMap<u64, String>,
    /// Ключ пункта → номер загрузки и обратно. Пока задание живо, повтор не
    /// нужен; по номеру ответа находится сам пункт.
    download_serials: HashMap<String, u64>,
    download_keys: HashMap<u64, String>,
    lrc_known: HashMap<String, bool>,

    player: Player,
    /// Что загружено: путь файла или id внешнего трека. В демо пусто.
    current_track: String,
    /// Локальный файл текущего трека: по нему ищется и сторожится текст.
    loaded_audio: Option<PathBuf>,
    /// Ключ сдвига текста в `lyricsOffsets`; пусто — сдвиг не хранится.
    offset_key: String,
    lyrics_path: Option<PathBuf>,
    lyrics_exist: bool,
    /// Изменяемый: редактор таймкодов правит метки на месте.
    lyrics: Lyrics,

    state: AppState,
    cache: RenderCache,
    art: AsciiArt,

    last_watch: Instant,
    last_lyrics_sig: u64,
    clear_cache_deadline: Option<Instant>,
    track_ended: bool,
    /// Трек сменился в этом кадре: запись текста прежнего трека отменяется.
    track_switched: bool,
    present_failed: bool,
}

impl App {
    /// Всё до открытия терминала: очередь, первый трек, текст, арт и воркер.
    /// Ошибка первого трека печатается в обычную консоль, а не в кадр.
    pub fn start(
        options: Options,
        paths: Paths,
        config: Config,
        save_enabled: bool,
        logger: Logger,
    ) -> Start {
        let music_is_folder = paths.music.is_dir();
        let tracks = if paths.music.is_file() {
            vec![absolute_text(&paths.music)]
        } else if music_is_folder {
            let found = scan_music(&paths.music);
            logger.info(&format!(
                "треков в {}: {}",
                path_text(&paths.music),
                found.len()
            ));
            found
        } else {
            Vec::new()
        };

        let worker = SourceWorker::start(worker_settings(&config, &paths));
        let now = Instant::now();
        let mut app = Self {
            queue: config.queue.clone(),
            saved: config.clone(),
            options,
            paths,
            logger,
            config,
            save_enabled,
            last_save: now,
            tracks,
            music_is_folder,
            worker,
            serial: 0,
            net_serial: 0,
            lyrics_jobs: HashMap::new(),
            download_serials: HashMap::new(),
            download_keys: HashMap::new(),
            lrc_known: HashMap::new(),
            player: Player::new(),
            current_track: String::new(),
            loaded_audio: None,
            offset_key: String::new(),
            lyrics_path: None,
            lyrics_exist: false,
            lyrics: Lyrics::default(),
            state: AppState::default(),
            cache: RenderCache::default(),
            art: AsciiArt::default(),
            last_watch: now,
            last_lyrics_sig: 0,
            clear_cache_deadline: None,
            track_ended: false,
            track_switched: false,
            present_failed: false,
        };

        // Очередь из настроек — главный список, но новые файлы папки дописываются.
        app.add_folder_tracks();
        app.normalize_restored_queue();
        app.apply_saved_look();

        let index = app.first_track();
        app.queue.select(index);

        app.refresh_playlist();
        // Прерванные и новые загрузки продолжаются сами: очередь — это и есть
        // список того, что должно оказаться в кэше.
        app.resume_downloads();
        app.player.set_volume(app.config.volume);

        if app.options.demo {
            app.player.start_demo(DEMO_DURATION_MS);
            app.apply_track_view(None);
            // Демо проверяет интерфейс, поэтому текст берётся у первого трека папки.
            app.loaded_audio = app.tracks.first().map(PathBuf::from);
            app.load_lyrics_for(app.loaded_audio.clone());
            app.logger.info("запущен демо-режим");
        } else if let Some(index) = index {
            if !app.load_track(index, true) {
                return Start::Failed(app.state.notice.clone());
            }
        }

        // Отпечаток снимается сразу после открытия: иначе первый же кадр посчитал
        // бы текст новым и перечитал его.
        app.last_lyrics_sig = app.lyrics_signature();
        app.load_art();
        Start::Ready(Box::new(app))
    }

    // ------------------------------------------------------------------
    // Запуск
    // ------------------------------------------------------------------

    fn add_folder_tracks(&mut self) -> usize {
        add_missing_local_files(&mut self.queue, &self.tracks, same_path, |path| {
            let info = track_info_from_path(path);
            local_queue_item(path, info.title, info.artist)
        })
    }

    /// Загрузка не могла пережить выход: «downloading» снова «queued», а пропавший
    /// из кэша файл — причина скачать трек заново.
    fn normalize_restored_queue(&mut self) {
        for item in self.queue.items_mut() {
            if item.is_local() {
                item.state = DownloadState::Ready;
                if item.title.is_empty() {
                    let info = track_info_from_path(&item.id);
                    item.title = info.title;
                    item.artist = info.artist;
                }
                continue;
            }
            if item.state == DownloadState::Downloading {
                item.state = DownloadState::Queued;
                item.progress = 0;
            }
            if !item.path.is_empty() && !file_exists(Path::new(&item.path)) {
                item.path.clear();
            }
            if item.path.is_empty()
                && matches!(item.state, DownloadState::Ready | DownloadState::Error)
            {
                item.state = DownloadState::Queued;
                item.error.clear();
            }
        }
    }

    /// Оформление и текст из настроек; `--theme` важнее файла.
    fn apply_saved_look(&mut self) {
        let state = &mut self.state;
        state.visible_lines = clamp_visible_lyric_lines(self.config.lyrics_lines);
        if let Some(mode) = parse_lyrics_mode(&self.config.lyrics_mode) {
            state.lyrics_mode = mode;
        }
        let theme = if self.options.theme.is_empty() {
            &self.config.theme
        } else {
            &self.options.theme
        };
        state.theme = theme_index_by_name(theme).unwrap_or(0);
        if !self.options.theme.is_empty() && theme_index_by_name(&self.options.theme).is_none() {
            self.logger.warning(&format!(
                "тема не найдена, взята по умолчанию: {}",
                self.options.theme
            ));
        }
        if let Some(layout) = LayoutMode::by_name(&self.config.layout_mode) {
            state.layout_mode = layout;
        }
        if let Some(bars) = BarStyle::by_name(&self.config.bar_style) {
            state.bar_style = bars;
        }
        state.art_scale = clamp_art_scale(self.config.art_scale);
        state.art_speed = clamp_art_speed(self.config.art_speed);
        state.center = self.config.center;
    }

    /// Первый трек: аргумент, затем сохранённый путь, затем курсор очереди,
    /// затем первый пункт. Пустая очередь — валидный старт без `assets`.
    fn first_track(&mut self) -> Option<usize> {
        let explicit = !self.options.audio.is_empty();
        let requested = if explicit {
            absolute_text(Path::new(&self.options.audio))
        } else {
            self.config.track.clone()
        };

        let mut index = None;
        if !requested.is_empty() {
            index = self.queue.items().iter().position(|item| {
                if item.is_local() {
                    same_path(&item.id, &requested)
                } else {
                    item.id == requested
                }
            });
        }
        if index.is_none() && explicit {
            // Файл вне очереди: открываем его как локальный пункт.
            let info = track_info_from_path(&requested);
            self.queue
                .add(local_queue_item(requested, info.title, info.artist));
            index = Some(self.queue.len() - 1);
        }
        index
            .or(self.queue.selected())
            .or((!self.queue.is_empty()).then_some(0))
    }

    fn load_art(&mut self) {
        match read_text(&self.paths.art) {
            Some(text) => {
                if !self.art.load_from_text(&text) {
                    self.logger
                        .warning(&format!("ASCII-арт пуст: {}", path_text(&self.paths.art)));
                }
            }
            None => self.logger.warning(&format!(
                "ASCII-арт не найден: {}",
                path_text(&self.paths.art)
            )),
        }
    }

    // ------------------------------------------------------------------
    // Очередь на экране
    // ------------------------------------------------------------------

    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn index_by_key(&self, key: &str) -> Option<usize> {
        self.queue
            .items()
            .iter()
            .position(|item| item_key(item) == key)
    }

    /// Очередь на экране — только видимые поля: пути остаются здесь.
    fn refresh_playlist(&mut self) {
        let known = &mut self.lrc_known;
        let paths = &self.paths;
        self.state.playlist = self
            .queue
            .items()
            .iter()
            .map(|item| PlaylistItem {
                title: item_title(item),
                artist: item_artist(item),
                badge: queue_badge(item.source).to_owned(),
                status: item.status_text(),
                lrc: has_lyrics(known, item, paths),
                external: item.is_external(),
            })
            .collect();
        self.state.track.count = self.queue.len();
    }

    fn apply_track_view(&mut self, index: Option<usize>) {
        let item = index.and_then(|index| self.queue.items().get(index));
        let track = &mut self.state.track;
        track.title = item.map(item_title).unwrap_or_default();
        track.artist = item.map(item_artist).unwrap_or_default();
        track.badge = item
            .map(|item| queue_badge(item.source).to_owned())
            .unwrap_or_default();
        track.status = item.map(QueueItem::status_text).unwrap_or_default();
        track.source = item.map_or(SourceKind::Local, |item| item.source);
        track.index = item.and(index);
        track.count = self.queue.len();
        // Курсор очереди стоит на играющем треке.
        self.state.cursor = track.index;
    }

    fn current_index(&self) -> Option<usize> {
        self.state
            .track
            .index
            .filter(|&index| index < self.queue.len())
    }

    // ------------------------------------------------------------------
    // Загрузки внешних треков в кэш
    // ------------------------------------------------------------------

    /// `quiet` — автоматический запуск: не перебивать сообщение экрана.
    fn queue_download(&mut self, index: usize, quiet: bool) -> bool {
        let Some(item) = self.queue.items().get(index) else {
            return false;
        };
        if !item.is_external() {
            return false;
        }
        if item.source == SourceKind::Spotify {
            if !quiet {
                self.state.notice =
                    "Spotify has metadata only: there is no audio to download".to_owned();
            }
            return false;
        }
        let key = item_key(item);
        if self.download_serials.contains_key(&key) {
            if !quiet {
                self.state.notice = format!("Already downloading: {}", item_title(item));
            }
            return false;
        }
        if !item.path.is_empty() && file_exists(Path::new(&item.path)) {
            return false;
        }

        // Расширение знает только ответ сервера, поэтому передаётся папка, а
        // имя файла выбирает воркер.
        let track = item_as_track(item);
        let title = item_title(item);
        let dir = self
            .paths
            .audio_cache()
            .join(cache_source_folder(item.source));
        let serial = self.next_serial();
        if let Some(item) = self.queue.items_mut().get_mut(index) {
            item.path.clear();
            item.state = DownloadState::Queued;
            item.progress = 0;
            item.error.clear();
        }
        self.download_serials.insert(key.clone(), serial);
        self.download_keys.insert(serial, key);
        self.worker
            .submit(SourceRequest::Download { serial, track, dir });
        if !quiet {
            self.state.notice = format!("Downloading {title}");
        }
        true
    }

    fn resume_downloads(&mut self) {
        for index in 0..self.queue.len() {
            let item = &self.queue.items()[index];
            let pending = matches!(
                item.state,
                DownloadState::Queued | DownloadState::Downloading | DownloadState::Preview
            );
            if item.is_external() && item.source != SourceKind::Spotify && pending {
                self.queue_download(index, true);
            }
        }
    }

    // ------------------------------------------------------------------
    // Трек и его текст
    // ------------------------------------------------------------------

    fn load_lyrics_for(&mut self, audio: Option<PathBuf>) {
        self.lyrics_path = lyrics_for_track(
            audio.as_deref(),
            self.paths.configured_lyrics.as_deref(),
            &self.paths.synced,
        );
        let text = self.lyrics_path.as_deref().and_then(read_text);
        self.lyrics_exist = text.is_some();
        self.lyrics = parse_lyrics(text.as_deref().unwrap_or_default());
        if let (Some(path), false) = (&self.lyrics_path, self.lyrics_exist) {
            self.logger
                .warning(&format!("файл текста не найден: {}", path_text(path)));
        }
        let file = self
            .lyrics_path
            .as_deref()
            .map_or_else(|| "не найден".to_owned(), path_text);
        let offset = if self.lyrics.has_offset {
            format!(", offset {}", self.lyrics.offset)
        } else {
            String::new()
        };
        self.logger.info(&format!(
            "текст: строк {}, файл {file}{offset}",
            self.lyrics.lines.len()
        ));
    }

    /// Отпечаток файлов текста текущего трека: время папки ловит появление
    /// и удаление LRC, время файла — правку меток. Явно заданный текст не
    /// сторожится: подменять его на лету нельзя.
    fn lyrics_signature(&self) -> u64 {
        let Some(audio) = &self.loaded_audio else {
            return 0;
        };
        if self.paths.configured_lyrics.is_some() {
            return 0;
        }
        let mut stamp: u64 = 14_695_981_039_346_656_037;
        let synced = &self.paths.synced;
        mix_stamp(&mut stamp, synced);
        // Папку трека сторожим, только если она не папка музыки: у той свой сторож.
        if let Some(parent) = audio.parent() {
            if parent != self.paths.music {
                mix_stamp(&mut stamp, parent);
            }
        }
        if let Some(name) = audio.file_name() {
            for extension in ["lrc", "txt"] {
                mix_stamp(&mut stamp, &synced.join(name).with_extension(extension));
            }
        }
        mix_stamp(&mut stamp, &audio.with_extension("lrc"));
        stamp
    }

    /// Сдвиг текущего трека — в живые настройки. Вызывается перед сменой
    /// трека и записью: вернувшись к треку, получишь тот же сдвиг, даже с
    /// `--no-save`. В `lyricsOffsets` только ненулевые сдвиги (`codeRM.md` §14).
    fn store_offset(&mut self) {
        if self.offset_key.is_empty() {
            return;
        }
        if self.state.lyrics_offset == 0 {
            self.config.lyrics_offsets.remove(&self.offset_key);
        } else {
            self.config
                .lyrics_offsets
                .insert(self.offset_key.clone(), self.state.lyrics_offset);
        }
    }

    /// Открытие трека вместе с текстом и сдвигом. Ошибка — в `state.notice`.
    fn load_track(&mut self, index: usize, resume_saved_position: bool) -> bool {
        let Some(item) = self.queue.items().get(index).cloned() else {
            return false;
        };
        self.store_offset();
        if item.is_external() {
            return self.load_external(index, &item);
        }

        let audio = PathBuf::from(&item.id);
        self.player.close();
        if let Err(error) = self.player.open(&audio) {
            self.state.notice = error.to_string();
            return false;
        }
        self.current_track = item.id.clone();
        self.loaded_audio = Some(audio.clone());
        self.apply_track_view(Some(index));

        // Сдвиг текста хранится по пути трека, поэтому у каждой записи он свой.
        self.offset_key = lyrics_offset_key(&self.config.lyrics_offsets, &self.current_track);
        self.state.lyrics_offset = 0;
        if let Some(&stored) = self.config.lyrics_offsets.get(&self.offset_key) {
            self.state.lyrics_offset = stored;
            self.logger.info(&format!(
                "сдвиг текста из настроек: {}",
                format_lyric_offset(stored)
            ));
        }
        self.load_lyrics_for(Some(audio));

        // Позиция продолжается только для того же файла: чужой трек с нуля.
        let same_track =
            resume_saved_position && same_path(&self.config.track, &self.current_track);
        let start = if same_track && !self.options.fresh && self.config.resume {
            resume_position(self.config.position, self.player.duration(), RESUME_TAIL_MS)
        } else {
            0
        };
        if start > 0 {
            self.player.seek(start);
            self.state.notice = format!("Resumed at {}", format_time(start));
            self.logger
                .info(&format!("продолжение с {}", format_time(start)));
        } else if resume_saved_position && self.options.fresh {
            self.state.notice = "Started from the beginning".to_owned();
        }
        true
    }

    /// Внешний трек играется из кэша как обычный файл. Пока файла нет — просим
    /// загрузку, звук появится сам по событию `Downloaded`.
    fn load_external(&mut self, index: usize, item: &QueueItem) -> bool {
        self.player.close();
        self.current_track = item.id.clone();
        self.loaded_audio = None;
        self.offset_key.clear();
        self.state.lyrics_offset = 0;
        self.apply_track_view(Some(index));

        // Текст внешнего трека лежит в кэше LRCLIB: рядом с аудио его нет.
        let lyrics_path = self
            .paths
            .lyrics_cache()
            .join(cache_file_name(&item_as_track(item)));
        let text = read_text(&lyrics_path);
        self.lyrics_exist = text.is_some();
        self.lyrics = parse_lyrics(text.as_deref().unwrap_or_default());
        self.lyrics_path = Some(lyrics_path);

        let badge = queue_badge(item.source);
        let cached = PathBuf::from(&item.path);
        if item.playable() && file_exists(&cached) {
            if let Err(error) = self.player.open(&cached) {
                self.state.notice = error.to_string();
                self.logger.warning(&format!(
                    "скачанный трек не открылся: {}",
                    path_text(&cached)
                ));
                return false;
            }
            // Сдвиг привязан к источнику и id, а не к пути в кэше: кэш можно
            // очистить, а настройка должна остаться.
            self.offset_key = item_key(item);
            if let Some(&stored) = self.config.lyrics_offsets.get(&self.offset_key) {
                self.state.lyrics_offset = stored;
            }
            self.state.notice = format!("{badge} {}", item_title(item));
            return true;
        }

        if !item.path.is_empty() {
            if let Some(item) = self.queue.items_mut().get_mut(index) {
                item.path.clear();
            }
        }
        self.queue_download(index, true);
        let status = self
            .queue
            .items()
            .get(index)
            .map(QueueItem::status_text)
            .unwrap_or_default();
        self.state.notice = if status.is_empty() {
            format!("{badge} not downloaded yet")
        } else {
            format!("{badge} {status}")
        };
        true
    }

    /// Переход к другому треку. Редактор таймкодов относится к прежней
    /// записи: он закрывается, несохранённые метки теряются.
    fn switch_track(&mut self, index: usize) {
        let dropped_edits = self.state.edit_mode || self.state.lyrics_dirty;
        self.state.edit_mode = false;
        self.state.edit_index = 0;
        self.state.lyrics_dirty = false;
        self.track_switched = true;

        if !self.load_track(index, false) {
            return;
        }
        self.queue.select(Some(index));
        let Some(item) = self.queue.items().get(index) else {
            return;
        };
        let status = item.status_text();
        let id = item.id.clone();
        self.state.notice = format!(
            "Track {}/{}: {}{}{}",
            index + 1,
            self.queue.len(),
            to_upper_ascii(&self.state.track.title),
            if status.is_empty() {
                String::new()
            } else {
                format!("  ({status})")
            },
            if dropped_edits {
                "  (timing edits dropped)"
            } else {
                ""
            }
        );
        self.logger.info(&format!("выбран трек: {id}"));
    }

    // ------------------------------------------------------------------
    // Сохранение
    // ------------------------------------------------------------------

    /// Снимок состояния для `config.json`.
    fn snapshot(&mut self) -> Config {
        self.store_offset();
        let mut next = self.saved.clone();
        next.volume = self.player.volume();
        if !self.options.demo && !self.current_track.is_empty() {
            next.track = self.current_track.clone();
            next.position = if self.player.is_open() {
                resume_position(
                    self.player.position(),
                    self.player.duration(),
                    RESUME_TAIL_MS,
                )
            } else {
                0
            };
        }
        // Очередь — источник правды: выбранный пункт и состояния загрузки
        // переживают перезапуск.
        if let Some(index) = self.current_index() {
            self.queue.select(Some(index));
        }
        next.queue = self.queue.clone();
        next.lrclib = self.config.lrclib.clone();
        next.net = self.config.net.clone();
        next.lyrics_offsets = self.config.lyrics_offsets.clone();
        next.lyrics_lines = self.state.visible_lines;
        next.lyrics_mode = lyrics_mode_name(self.state.lyrics_mode).to_owned();
        next.theme = theme_name(self.state.theme).to_owned();
        next.layout_mode = self.state.layout_mode.name().to_owned();
        next.bar_style = self.state.bar_style.name().to_owned();
        next.art_scale = clamp_art_scale(self.state.art_scale);
        next.art_speed = clamp_art_speed(self.state.art_speed);
        next.center = self.state.center;
        next
    }

    /// Запись только при реальном изменении. Не записалось — больше не пытаемся,
    /// чтобы не сыпать ошибками каждые 20 секунд.
    fn save_now(&mut self, quiet: bool) {
        if !self.save_enabled {
            self.store_offset();
            return;
        }
        let next = self.snapshot();
        // Сравнение по сериализованному виду не надо расширять при новых полях.
        let text = write_config(&next);
        if text == write_config(&self.saved) {
            return;
        }
        if let Err(error) = write_file_atomic(&self.paths.config, &text) {
            self.logger
                .warning(&format!("настройки не записаны: {error}"));
            self.save_enabled = false;
            return;
        }
        if !quiet {
            self.logger.info(&format!(
                "состояние сохранено: громкость {}, позиция {}",
                next.volume,
                format_time(next.position)
            ));
        }
        self.saved = next;
    }

    /// Редактор таймкодов просит запись файла; экран файлов не трогает.
    fn save_lyrics(&mut self) {
        // У файла LRC ложится рядом. У внешнего трека файла нет: правится сам
        // кэш LRCLIB, иначе следующее открытие правки не увидело бы. В демо —
        // `<текст>-edited.lrc`.
        let external = self
            .current_index()
            .is_some_and(|index| self.queue.items()[index].is_external());
        let target = if self.loaded_audio.is_none() && external {
            self.lyrics_path.clone()
        } else if self.options.demo {
            lyrics_save_path(None, self.lyrics_path.as_deref())
        } else {
            lyrics_save_path(self.loaded_audio.as_deref(), self.lyrics_path.as_deref())
        };
        let Some(target) = target else {
            self.state.notice = "No file to save the lyrics to".to_owned();
            return;
        };

        // Сдвиг запекается в файл, чтобы LRC был верен и без настроек. Если
        // настройки не пишутся, сдвиг остаётся отдельным: иначе при следующем
        // запуске он лёг бы на уже сдвинутые метки второй раз.
        let mut output = self.lyrics.clone();
        let baked = if self.save_enabled {
            self.state.lyrics_offset
        } else {
            0
        };
        bake_lyric_offset(&mut output.lines, baked);
        match write_file_atomic(&target, &write_lyrics(&output)) {
            Ok(()) => {
                self.lyrics_path = Some(target.clone());
                self.lyrics_exist = true;
                self.state.lyrics_dirty = false;
                // Файл записан нами: сторож не должен принять его за чужую правку.
                self.last_lyrics_sig = self.lyrics_signature();
                if baked != 0 {
                    self.lyrics = output;
                    self.state.lyrics_offset = 0;
                    // Сразу: иначе при сбое между LRC и config.json сдвиг лёг бы
                    // на запечённые метки снова.
                    self.save_now(true);
                }
                self.state.notice = format!("Lyrics saved: {}", path_text(&target));
                self.logger
                    .info(&format!("таймкоды сохранены: {}", path_text(&target)));
            }
            Err(error) => {
                self.state.notice = format!("Lyrics not saved: {error}");
                self.logger
                    .warning(&format!("таймкоды не сохранены: {error}"));
            }
        }
    }
}

fn worker_settings(config: &Config, paths: &Paths) -> WorkerSettings {
    WorkerSettings {
        net: config.net.clone(),
        lrclib: config.lrclib.clone(),
        lyrics_cache: paths.lyrics_cache(),
    }
}

impl App {
    // ------------------------------------------------------------------
    // S8: поиск, добавление и настройки источников
    // ------------------------------------------------------------------

    fn local_hits_for(&mut self, query: &str) -> Vec<SearchHit> {
        let mut hits = Vec::new();
        for item in self.queue.items() {
            if !item.is_local() {
                continue;
            }
            let title = item_title(item);
            let artist = item_artist(item);
            if !query.is_empty()
                && !contains_fold(&title, query)
                && !contains_fold(&artist, query)
                && !contains_fold(&item.id, query)
            {
                continue;
            }
            let mut hit = make_hit(item_as_track(item));
            hit.status = if has_lyrics(&mut self.lrc_known, item, &self.paths) {
                "file  LRC".to_owned()
            } else {
                "file".to_owned()
            };
            hits.push(hit);
        }
        hits
    }

    fn add_local_preview(&mut self, raw: &str) {
        let mut path = PathBuf::from(raw);
        if path.is_relative() {
            path = self.paths.base.join(path);
        }
        if !file_exists(&path) {
            self.state.add_error = format!("File not found: {}", path_text(&path));
            return;
        }
        let id = absolute_text(&path);
        let info = track_info_from_path(&id);
        self.state.add_preview = vec![SourceTrack {
            kind: SourceKind::Local,
            id,
            title: info.title,
            artist: info.artist,
            ..SourceTrack::default()
        }];
        self.state.add_preview_ready = true;
        self.state.add_preview_query = self.state.input.clone();
        self.state.add_error.clear();
        self.state.notice = "ENTER adds the file to the queue".to_owned();
    }

    fn submit_add(&mut self) {
        let text = self.state.input.trim().to_owned();
        self.state.add_error.clear();
        self.state.add_preview_ready = false;
        self.state.add_preview.clear();
        if text.is_empty() {
            self.state.add_error = "Paste a link or type a query".to_owned();
            return;
        }

        let link = parse_source_link(&text);
        match link.kind {
            SourceKind::Local => {
                let raw = if link.id.is_empty() { &text } else { &link.id };
                self.add_local_preview(raw);
            }
            SourceKind::Deezer | SourceKind::Spotify => {
                self.state.add_error = format!("{} is not connected yet", link.kind.name());
            }
            // Не ссылка: ищем по локальной очереди.
            SourceKind::Unknown => {
                let hits = self.local_hits_for(&text);
                if hits.is_empty() {
                    self.state.add_error = "No local tracks match".to_owned();
                    return;
                }
                self.state.add_preview = hits.into_iter().map(|hit| hit.track).collect();
                self.state.add_preview_ready = true;
                self.state.add_preview_query = self.state.input.clone();
                self.state.notice = "ENTER adds the found tracks".to_owned();
            }
        }
    }

    fn add_tracks(&mut self, tracks: Vec<SourceTrack>) {
        let mut added = 0usize;
        for track in tracks {
            if track.kind == SourceKind::Unknown || track.id.is_empty() {
                continue;
            }
            let candidate = queue_item_from_track(&track);
            if self
                .queue
                .items()
                .iter()
                .any(|existing| same_item(existing, &candidate))
            {
                continue;
            }
            // Знание про текст считается заново: у файла LRC может уже лежать рядом.
            self.lrc_known.remove(&item_key(&candidate));
            self.queue.add(candidate);
            // Новый внешний трек сразу уходит в загрузку.
            self.queue_download(self.queue.len() - 1, true);
            added += 1;
        }
        if added == 0 {
            self.state.notice = "Nothing new to add".to_owned();
            return;
        }
        self.refresh_playlist();
        self.state.screen = Screen::Player;
        self.state.input.clear();
        self.state.add_preview_ready = false;
        self.state.add_preview.clear();
        self.save_now(true);
        self.state.notice = format!(
            "Added {added} {} to the queue",
            if added == 1 { "track" } else { "tracks" }
        );
    }

    fn submit_lyrics(&mut self, index: usize) {
        let Some(item) = self.queue.items().get(index).cloned() else {
            return;
        };
        let serial = self.next_serial();
        self.lyrics_jobs.insert(serial, item_key(&item));
        self.worker.submit(SourceRequest::Lyrics {
            serial,
            track: item_as_track(&item),
            audio: item.is_local().then(|| PathBuf::from(&item.id)),
            force: true,
        });
        self.state.notice = "Looking for lyrics...".to_owned();
    }

    /// Новый воркер с текущими настройками. Ответов старого уже не будет, поэтому
    /// его задания забываются, а загрузки перезапускаются: иначе пункты застряли
    /// бы в «downloading», а повтор отвечал бы «Already downloading».
    fn reset_worker(&mut self) {
        self.worker.stop();
        self.worker = SourceWorker::start(worker_settings(&self.config, &self.paths));
        self.download_serials.clear();
        self.download_keys.clear();
        self.lyrics_jobs.clear();
        self.state.add_busy = false;
        for item in self.queue.items_mut() {
            if item.state == DownloadState::Downloading {
                item.state = DownloadState::Queued;
                item.progress = 0;
            }
        }
        self.resume_downloads();
    }

    fn fill_sources(&mut self) {
        self.state.sources = SourcesForm {
            lrclib_enabled: self.config.lrclib.enabled,
            proxy: self.config.net.proxy.clone(),
            cache_limit_mb: i32::try_from(self.config.net.cache_limit_mb).unwrap_or(i32::MAX),
            ..SourcesForm::default()
        };
    }

    fn apply_sources(&mut self) {
        let form = &self.state.sources;
        self.config.lrclib.enabled = form.lrclib_enabled;
        self.config.net.proxy = form.proxy.trim().to_owned();
        self.config.net.cache_limit_mb = i64::from(form.cache_limit_mb.max(0));
        self.reset_worker();
        self.save_now(true);
        self.lrc_known.clear();
        self.refresh_playlist();
        self.state.notice = "Sources updated".to_owned();
    }

    fn request_clear_cache(&mut self) {
        let now = Instant::now();
        if self
            .clear_cache_deadline
            .is_none_or(|deadline| now >= deadline)
        {
            self.clear_cache_deadline = Some(now + CLEAR_CACHE_WINDOW);
            self.state.notice = "Press W or ENTER again within 5 s to clear the cache".to_owned();
            return;
        }
        self.clear_cache_deadline = None;
        // Текущий внешний трек играется из кэша, а открытый файл Windows удалить
        // не даст: сначала закрываем плеер.
        if self
            .current_index()
            .is_some_and(|index| self.queue.items()[index].is_external())
        {
            self.player.close();
        }
        match fs::remove_dir_all(&self.paths.cache_root) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                self.state.notice = format!("Cache not cleared: {error}");
                return;
            }
            _ => {}
        }
        // Пути в очереди указывали в удалённую папку: пункт снова ждёт загрузки.
        for item in self.queue.items_mut() {
            if !item.is_external() {
                continue;
            }
            item.path.clear();
            item.progress = 0;
            item.error.clear();
            if item.source == SourceKind::Spotify {
                item.state = DownloadState::MetadataOnly;
            } else if item.state != DownloadState::Unavailable {
                item.state = DownloadState::Queued;
            }
        }
        self.lrc_known.clear();
        self.refresh_playlist();
        self.state.notice = "Cache cleared".to_owned();
        self.logger.info(&format!(
            "кэш очищен: {}",
            path_text(&self.paths.cache_root)
        ));
    }

    fn open_service(&mut self, choice: SourceKind) {
        let Some(index) = self.current_index() else {
            self.state.notice = "No track selected".to_owned();
            return;
        };
        let item = &self.queue.items()[index];
        self.state.notice = if item.is_local() {
            "This track has no service page".to_owned()
        } else if item.source != choice {
            format!("This track is not from {}", choice.name())
        } else {
            match open_in_shell(&service_url(item)) {
                Ok(()) => format!("Opened in {}", choice.name()),
                Err(_) if service_url(item).is_empty() => {
                    "This track has no service page".to_owned()
                }
                Err(error) => error,
            }
        };
    }

    // ------------------------------------------------------------------
    // Ответы воркера
    // ------------------------------------------------------------------

    fn handle_event(&mut self, event: SourceEvent) {
        match event {
            SourceEvent::Lyrics { serial, result } => self.on_lyrics(serial, result),
            SourceEvent::NetCheck { serial, result } => {
                if serial != self.net_serial {
                    return;
                }
                match result {
                    Ok(report) => {
                        self.state.sources_report = report;
                        self.state.notice = "Network check finished".to_owned();
                    }
                    Err(error) => {
                        self.state.notice = format!("Network check failed: {error}");
                        self.state.sources_report = error;
                    }
                }
            }
            SourceEvent::Downloaded { serial, result } => self.on_downloaded(serial, result),
        }
    }

    fn on_lyrics(&mut self, serial: u64, result: Result<PathBuf, String>) {
        let Some(key) = self.lyrics_jobs.remove(&serial) else {
            return;
        };
        let Some(index) = self.index_by_key(&key) else {
            return;
        };
        let current = Some(index) == self.state.track.index;
        match result {
            Err(error) => {
                self.lrc_known.insert(key, false);
                if current {
                    self.state.notice = format!(
                        "Lyrics: {}",
                        if error.is_empty() {
                            "not found"
                        } else {
                            error.as_str()
                        }
                    );
                }
            }
            Ok(path) => {
                self.lrc_known.insert(key, true);
                if current {
                    if self.loaded_audio.is_some() {
                        self.load_lyrics_for(self.loaded_audio.clone());
                        self.last_lyrics_sig = self.lyrics_signature();
                    } else if let Some(text) = read_text(&path) {
                        self.lyrics = parse_lyrics(&text);
                        self.lyrics_exist = true;
                        self.lyrics_path = Some(path);
                    }
                    self.state.notice = "Lyrics found".to_owned();
                }
            }
        }
        self.refresh_playlist();
    }

    fn on_downloaded(
        &mut self,
        serial: u64,
        result: Result<crate::worker::Downloaded, crate::worker::DownloadFailure>,
    ) {
        // Нет номера — задание отменено (сброс воркера).
        let Some(key) = self.download_keys.remove(&serial) else {
            return;
        };
        self.download_serials.remove(&key);
        // Пункт могли убрать из очереди, пока шла загрузка.
        let Some(index) = self.index_by_key(&key) else {
            return;
        };
        let current = Some(index) == self.state.track.index;
        let title = item_title(&self.queue.items()[index]);
        let ok = result.is_ok();
        match result {
            Err(failure) => {
                if let Some(item) = self.queue.items_mut().get_mut(index) {
                    item.progress = 0;
                    item.state = if failure.unavailable {
                        DownloadState::Unavailable
                    } else {
                        DownloadState::Error
                    };
                    item.error = failure.message.clone();
                }
                let reason = if failure.message.is_empty() {
                    title.clone()
                } else {
                    failure.message.clone()
                };
                let (prefix, log) = if failure.unavailable {
                    ("Unavailable: ", "трек недоступен")
                } else {
                    ("Download failed: ", "загрузка не удалась")
                };
                self.state.notice = format!("{prefix}{reason}");
                self.logger
                    .warning(&format!("{log}: {title} — {}", failure.message));
            }
            Ok(done) => {
                let path = path_text(&done.path);
                if let Some(item) = self.queue.items_mut().get_mut(index) {
                    item.path = path.clone();
                    item.progress = 100;
                    item.error.clear();
                    item.state = if done.state == DownloadState::Preview {
                        DownloadState::Preview
                    } else {
                        DownloadState::Ready
                    };
                }
                self.logger.info(&format!("скачано: {title} -> {path}"));
                if current {
                    // Файл появился: открываем сразу, без второго Enter.
                    self.load_track(index, false);
                } else {
                    self.state.notice = format!("Downloaded: {title}");
                }
            }
        }
        self.refresh_playlist();
        if current && ok {
            self.apply_track_view(Some(index));
        }
        self.save_now(true);
    }

    // ------------------------------------------------------------------
    // Просьбы экрана
    // ------------------------------------------------------------------

    fn handle_action(&mut self, action: ScreenAction) {
        match action {
            ScreenAction::Play(index) => self.play(index),
            ScreenAction::ChangeTrack(delta) => self.change_track(delta),
            // Метки прежнего трека не должны лечь в файл нового.
            ScreenAction::SaveLyrics if self.track_switched => {}
            ScreenAction::SaveLyrics => self.save_lyrics(),
            ScreenAction::SaveSettings => self.save_now(true),
            ScreenAction::AddSubmit => self.submit_add(),
            ScreenAction::AddConfirm => {
                let tracks = self.state.add_preview.clone();
                self.add_tracks(tracks);
            }
            ScreenAction::FetchLyrics(index) => self.submit_lyrics(index),
            ScreenAction::OpenService(kind) => self.open_service(kind),
            ScreenAction::ClearCache | ScreenAction::Sources(SourcesAction::ClearCache) => {
                self.request_clear_cache();
            }
            ScreenAction::FillSources => self.fill_sources(),
            ScreenAction::ApplySources => self.apply_sources(),
            ScreenAction::Sources(SourcesAction::WarpPreset) => {
                self.state.sources.proxy = warp_local_proxy(WARP_PROXY_PORT);
                self.apply_sources();
                self.state.notice = "Proxy set to the WARP preset".to_owned();
            }
            ScreenAction::Sources(SourcesAction::NetCheck) => {
                let serial = self.next_serial();
                self.net_serial = serial;
                self.state.notice = "Checking the network...".to_owned();
                self.worker.submit(SourceRequest::NetCheck { serial });
            }
        }
    }

    /// Выбор в очереди: тот же файл — с начала, тот же внешний трек — из кэша
    /// или снова в загрузку, другой — переход.
    fn play(&mut self, requested: usize) {
        if self.options.demo {
            self.state.notice = "Demo mode has no track list".to_owned();
            return;
        }
        let Some(item) = self.queue.items().get(requested) else {
            return;
        };
        let local = item.is_local();
        let cached = item.playable() && file_exists(Path::new(&item.path));
        if Some(requested) != self.state.track.index {
            self.switch_track(requested);
        } else if local {
            self.player.seek(0);
            self.state.notice = "Track restarted from the beginning".to_owned();
        } else if cached && self.player.is_open() {
            self.state.notice = "Playing from the cache".to_owned();
        } else if cached {
            self.load_track(requested, false);
        } else {
            self.queue_download(requested, false);
        }
    }

    fn change_track(&mut self, delta: i32) {
        if self.options.demo {
            self.state.notice = "Demo mode has no track list".to_owned();
            return;
        }
        let count = i32::try_from(self.queue.len()).unwrap_or(i32::MAX);
        let current = self
            .state
            .track
            .index
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1);
        let next = advance_index(current, count, delta);
        match usize::try_from(next) {
            Err(_) => {
                self.state.notice = if self.queue.is_empty() {
                    "The queue is empty"
                } else {
                    "No playable track"
                }
                .to_owned();
            }
            Ok(next) if Some(next) == self.state.track.index => {
                self.state.notice = "Only one track in the queue".to_owned();
            }
            Ok(next) => self.switch_track(next),
        }
    }

    // ------------------------------------------------------------------
    // Живые папки: music и synced читаются заново без перезапуска
    // ------------------------------------------------------------------

    fn watch(&mut self, now: Instant) {
        if now.duration_since(self.last_watch) < WATCH_INTERVAL {
            return;
        }
        self.last_watch = now;

        if self.music_is_folder {
            let found = scan_music(&self.paths.music);
            if found != self.tracks {
                self.tracks = found;
                let added = self.add_folder_tracks();
                if added > 0 {
                    self.lrc_known.clear();
                    self.refresh_playlist();
                    self.save_now(true);
                    self.state.notice = if added == 1 {
                        "Added 1 track from the music folder".to_owned()
                    } else {
                        format!("Added {added} tracks from the music folder")
                    };
                    self.logger
                        .info(&format!("живая папка: добавлено треков {added}"));
                }
            }
        }

        // Позиция не трогается: подсветка сразу встаёт на строку текущего места.
        // Незаписанные метки редактора важнее файла: текст перечитается позже.
        let signature = self.lyrics_signature();
        if signature != self.last_lyrics_sig && !self.state.edit_mode && !self.state.lyrics_dirty {
            self.last_lyrics_sig = signature;
            let previous = self.lyrics_path.clone();
            self.load_lyrics_for(self.loaded_audio.clone());
            self.lrc_known.clear();
            self.refresh_playlist();
            self.state.notice = if previous != self.lyrics_path {
                if self.lyrics_exist {
                    "Lyrics found and synced"
                } else {
                    "Lyrics file removed"
                }
            } else {
                "Lyrics reloaded"
            }
            .to_owned();
        }
    }

    // ------------------------------------------------------------------
    // Главный цикл
    // ------------------------------------------------------------------

    /// Палитра темы плюс пользовательские цвета из настроек.
    fn palette_for(&self, theme: usize) -> Palette {
        let mut palette = make_palette(theme);
        for (key, value) in &self.config.theme_colors {
            apply_color_override(&mut palette, key, value);
        }
        palette
    }

    /// Один кадр без ввода и вывода: события, просьбы, сторожа, сохранение,
    /// конец трека.
    fn update(&mut self, now: Instant) {
        while let Some(event) = self.worker.poll() {
            self.handle_event(event);
        }
        for action in self.state.take_actions() {
            self.handle_action(action);
        }

        self.watch(now);
        if self.save_enabled && now.duration_since(self.last_save) >= SAVE_INTERVAL {
            self.last_save = now;
            self.save_now(true);
        }

        // Фейды и отложенная пауза двигаются раз в кадр.
        self.player.tick();

        // Конец трека: очередь играет дальше. Переход только на смене
        // состояния, иначе следующий кадр открывал бы трек заново.
        let ended = self.player.mode() == PlaybackMode::Finished;
        if ended
            && !self.track_ended
            && !self.player.paused()
            && !self.player.looped()
            && !self.options.demo
            && self.queue.len() > 1
        {
            self.change_track(1);
        }
        self.track_ended = ended;
    }

    /// Главный цикл. Терминал восстанавливается при выходе из функции (`Drop`)
    /// и при панике (хук из `main`).
    pub fn run(&mut self) -> Result<(), String> {
        let mut terminal =
            Terminal::new().map_err(|error| format!("терминал не открылся: {error}"))?;
        let mut canvas = Canvas::new();
        // RGB-темы выводятся только в терминале с VT.
        canvas.set_vt(terminal.vt());
        let mut applied_theme = None;
        let mut last_frame = Instant::now();

        while self.state.running {
            self.track_switched = false;
            handle_key(
                &mut self.player,
                &mut self.state,
                &mut self.lyrics,
                &self.cache,
            );
            let now = Instant::now();
            self.update(now);

            if applied_theme != Some(self.state.theme) {
                applied_theme = Some(self.state.theme);
                canvas.set_palette(self.palette_for(self.state.theme));
            }

            let gap = now.duration_since(last_frame);
            if gap > RESUME_GAP {
                // Возврат из сна: часы прыгнули, позиция пересинхронизируется.
                self.logger.info(&format!(
                    "возврат из сна ({} мс), кадр перерисован",
                    gap.as_millis()
                ));
                self.player.on_resume();
                canvas.invalidate();
            }
            last_frame = now;

            let (width, height) = terminal.size();
            canvas.begin(width, height);
            let uptime = i64::try_from(terminal.uptime().as_millis()).unwrap_or(i64::MAX);
            render(
                &mut canvas,
                &mut self.player,
                &self.art,
                &self.lyrics.lines,
                self.lyrics_exist,
                &mut self.cache,
                &self.state,
                uptime,
            );
            if let Err(error) = canvas.present(&mut terminal) {
                if !self.present_failed {
                    self.present_failed = true;
                    self.logger.warning(&format!("кадр не выведен: {error}"));
                }
            }
            thread::sleep(FRAME_DELAY);
        }

        self.save_now(false);
        self.player.close();
        self.worker.stop();
        self.logger.info("выход");
        drop(terminal);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_with_an_empty_queue_and_missing_assets() {
        let root = std::env::temp_dir().join(format!("slmr-empty-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let assets = root.join("assets");
        let paths = Paths {
            base: root.clone(),
            config: assets.join("config.json"),
            art: assets.join("ascii-art.txt"),
            music: assets.join("music"),
            synced: assets.join("synced"),
            configured_lyrics: None,
            cache_root: root.join("cache"),
        };

        let start = App::start(
            Options::default(),
            paths,
            Config::default(),
            false,
            Logger::default(),
        );
        let mut app = match start {
            Start::Ready(app) => app,
            Start::Failed(error) => panic!("пустой запуск не удался: {error}"),
        };
        assert!(app.queue.is_empty());
        assert!(app.current_track.is_empty());
        assert!(app.loaded_audio.is_none());

        app.player.close();
        app.worker.stop();
        let _ = fs::remove_dir_all(root);
    }
}
