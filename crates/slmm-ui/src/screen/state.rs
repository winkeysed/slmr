//! Состояние экрана: что показать и что попросить у `main`.
//!
//! Порт `AppState`, `RenderCache`, `TrackView` и типов экранов S8 из
//! `ui/screen.h`. Экран не знает ни про файлы, ни про сеть, ни про настройки:
//! данные приходят от `main`, а наружу уходят только просьбы [`ScreenAction`].
//! Флаги C++ (`addSubmit`, `openServiceRequest`, ...) заменены
//! очередью: `main` забирает её после кадра через [`AppState::take_actions`].

use slmm_core::appearance::{BarStyle, LayoutMode};
use slmm_core::layout::{Area, LineGrid};
use slmm_core::lyrics::LyricsMode;
use slmm_core::music_source::SourceTrack;
use slmm_core::source_link::SourceKind;

/// Стрелки и колесо мыши работают у той панели, что в фокусе.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Player,
    Playlist,
}

/// Экраны S8. `Player` — обычный кадр, остальные занимают тело окна.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Player,
    Add,
    Sources,
    Downloads,
    Services,
}

/// Строка очереди: то, что видно. Пути и id экрану не нужны, их знает `main`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaylistItem {
    pub title: String,
    pub artist: String,
    /// `[файл]`, `[DZ]`, `[SP]`.
    pub badge: String,
    /// `queued`, `downloading 43%`, `preview 30 s`, ...
    pub status: String,
    /// Рядом есть текст: плашка `[LRC]`.
    pub lrc: bool,
    pub external: bool,
}

/// Результат поиска: трек и то, как его показать. Что добавлять, решает `main`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchHit {
    pub track: SourceTrack,
    pub badge: String,
    pub status: String,
}

/// Строк в форме источников.
pub const SOURCES_ROW_COUNT: usize = 6;

/// Форма экрана источников. `main` заполняет её из настроек по
/// [`ScreenAction::FillSources`], забирает правки по
/// [`ScreenAction::ApplySources`] и сам пишет `config.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcesForm {
    pub lrclib_enabled: bool,
    pub proxy: String,
    /// 0 — без ограничения.
    pub cache_limit_mb: i32,
    pub row: usize,
    pub editing: bool,
    pub buffer: String,
}

impl Default for SourcesForm {
    fn default() -> Self {
        Self {
            lrclib_enabled: true,
            proxy: String::new(),
            cache_limit_mb: 0,
            row: 0,
            editing: false,
            buffer: String::new(),
        }
    }
}

/// Действия строк экрана источников, которые выполняет `main`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcesAction {
    /// Подставить локальный прокси WARP.
    WarpPreset,
    ClearCache,
    NetCheck,
}

/// Просьба экрана к `main`. Экран только складывает их в очередь, сеть, файлы
/// и список треков остаются у `main`, который разбирает очередь после кадра.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenAction {
    /// Воспроизвести пункт очереди.
    Play(usize),
    /// Перейти по списку: `-1` предыдущий, `+1` следующий.
    ChangeTrack(i32),
    /// Записать текст после правок в редакторе таймкодов.
    SaveLyrics,
    /// Изменились настройки текста или оформления: записать `config.json` сразу.
    SaveSettings,
    /// Add, Enter: разобрать ссылку или запрос из [`AppState::input`].
    AddSubmit,
    /// Add, Enter на готовом предпросмотре: добавить в очередь.
    AddConfirm,
    /// Y: скачать LRC для пункта очереди.
    FetchLyrics(usize),
    /// X: открыть трек в сервисе.
    OpenService(SourceKind),
    /// W: очистить кэш (с подтверждением у `main`).
    ClearCache,
    /// Экран источников только что открыт: заполнить форму из настроек.
    FillSources,
    /// Форму источников пора записать в настройки.
    ApplySources,
    Sources(SourcesAction),
}

/// Строка названия трека. Название и исполнитель приходят из `main`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackView {
    /// Пусто — трек не выбран, на экране точки.
    pub title: String,
    pub artist: String,
    /// Плашка источника в строке транспорта.
    pub badge: String,
    /// Состояние загрузки для внешнего трека.
    pub status: String,
    pub source: SourceKind,
    /// Положение в списке; `None` — выбранного трека нет.
    pub index: Option<usize>,
    /// Всего треков в списке.
    pub count: usize,
}

/// Кэш между кадрами: растянутые кадры обложки, окна списков, анимация строк
/// и клетки панелей последнего кадра для мыши.
#[derive(Clone, Debug)]
pub struct RenderCache {
    pub(crate) art_width: i32,
    pub(crate) art_height: i32,
    pub(crate) art_scale: i32,
    /// Кадры обложки, уже растянутые под панель: пересчитываются только при
    /// смене размера, масштаба или числа кадров.
    pub(crate) art_frames: Vec<Vec<String>>,
    /// Линии рамки: хранятся здесь, чтобы не выделять память каждый кадр.
    pub(crate) grid: LineGrid,
    /// Окна списков прошлого кадра: список не запрыгивает на каждом шаге.
    pub(crate) playlist_first: i32,
    pub(crate) sources_first: i32,
    pub(crate) downloads_first: i32,
    /// Плавная смена строк: активная строка прошлого кадра, сдвиг в клетках и
    /// время, к которому сдвиг догорит до нуля.
    pub(crate) lyric_active: Option<usize>,
    pub(crate) lyric_shift: i32,
    pub(crate) lyric_shift_end: i64,
    /// Клетки последнего кадра для мыши.
    pub art_area: Area,
    pub playlist_area: Area,
    pub seek_area: Area,
    pub volume_area: Area,
}

impl Default for RenderCache {
    fn default() -> Self {
        Self {
            art_width: -1,
            art_height: -1,
            art_scale: 100,
            art_frames: Vec::new(),
            grid: LineGrid::new(),
            playlist_first: 0,
            sources_first: 0,
            downloads_first: 0,
            lyric_active: None,
            lyric_shift: 0,
            lyric_shift_end: 0,
            art_area: Area::EMPTY,
            playlist_area: Area::EMPTY,
            seek_area: Area::EMPTY,
            volume_area: Area::EMPTY,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppState {
    pub running: bool,
    pub help_mode: bool,
    /// Подтверждение для нижней строки.
    pub notice: String,
    pub track: TrackView,
    /// Очередь для панели списка: заполняет `main`, экран только показывает.
    pub playlist: Vec<PlaylistItem>,
    pub focus: Focus,
    /// Курсор в списке; `None` — показывается играющий трек.
    pub cursor: Option<usize>,
    /// Шаг перемотки клавишами LEFT/RIGHT: 1, 5, 10 или 30 секунд.
    pub seek_step_ms: i64,
    /// Сдвиг текста относительно таймкодов файла.
    pub lyrics_offset: i64,
    pub visible_lines: usize,
    pub lyrics_mode: LyricsMode,
    /// Редактор таймкодов: какая строка следующая и были ли правки.
    pub edit_mode: bool,
    pub edit_index: usize,
    pub lyrics_dirty: bool,

    // Оформление: живёт в настройках, `main` пишет его по `SaveSettings`.
    pub theme: usize,
    pub bar_style: BarStyle,
    pub layout_mode: LayoutMode,
    pub art_scale: i32,
    /// Скорость вращения обложки, проценты.
    pub art_speed: i32,
    pub center: bool,

    // S8: экраны добавления, источников и загрузок.
    pub screen: Screen,
    /// Строка ввода для добавления файла.
    pub input: String,
    /// Фильтр источника: `Unknown` — все, `Local` — файлы.
    pub source_filter: SourceKind,

    pub add_busy: bool,
    pub add_preview_ready: bool,
    pub add_error: String,
    /// Строка ввода, для которой готов предпросмотр.
    pub add_preview_query: String,
    pub add_preview: Vec<SourceTrack>,

    pub sources: SourcesForm,
    /// Отчёт `--net-check` на экране источников.
    pub sources_report: String,
    pub service_cursor: usize,

    actions: Vec<ScreenAction>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            running: true,
            help_mode: false,
            notice: String::new(),
            track: TrackView::default(),
            playlist: Vec::new(),
            focus: Focus::Player,
            cursor: None,
            seek_step_ms: 5000,
            lyrics_offset: 0,
            visible_lines: 9,
            lyrics_mode: LyricsMode::Normal,
            edit_mode: false,
            edit_index: 0,
            lyrics_dirty: false,
            theme: 0,
            bar_style: BarStyle::Blocks,
            layout_mode: LayoutMode::Normal,
            art_scale: 100,
            art_speed: 100,
            center: false,
            screen: Screen::Player,
            input: String::new(),
            source_filter: SourceKind::Unknown,
            add_busy: false,
            add_preview_ready: false,
            add_error: String::new(),
            add_preview_query: String::new(),
            add_preview: Vec::new(),
            sources: SourcesForm::default(),
            sources_report: String::new(),
            service_cursor: 0,
            actions: Vec::new(),
        }
    }
}

impl AppState {
    /// Ставит просьбу в очередь. Одинаковые просьбы за кадр схлопываются, как
    /// схлопывались повторные взводы одного флага в C++.
    pub fn request(&mut self, action: ScreenAction) {
        if !self.actions.contains(&action) {
            self.actions.push(action);
        }
    }

    /// Просьбы с прошлого разбора в порядке появления; очередь пустеет.
    pub fn take_actions(&mut self) -> Vec<ScreenAction> {
        std::mem::take(&mut self.actions)
    }

    /// Просьбы, ещё не забранные `main`: для тестов и отладки.
    pub fn pending_actions(&self) -> &[ScreenAction] {
        &self.actions
    }

    /// Пункт очереди под курсором: курсор, иначе играющий трек, иначе первый.
    /// `None` — очередь пуста.
    pub fn queue_cursor(&self) -> Option<usize> {
        let count = self.playlist.len();
        if count == 0 {
            return None;
        }
        Some(self.cursor.or(self.track.index).unwrap_or(0).min(count - 1))
    }
}
