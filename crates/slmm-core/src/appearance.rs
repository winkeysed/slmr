//! Внешний вид: роли цвета, встроенные темы, пользовательские цвета из настроек,
//! символы полос, режим компоновки и масштаб обложки.
//!
//! Роль цвета — это не цвет, а место в интерфейсе: рамка, акцент, ошибка. Тема
//! подставляет в роль цвет, поэтому интерфейс красится по смыслу, а не по вкусу.
//!
//! Порт `src/core/appearance.h`. Атрибут консоли собирается из индекса
//! 16-цветной палитры арифметикой, а RGB-темы несут тройки байт; раскладку
//! цветов по клеткам делает `slmm-ui`.

/// Роль цвета. Порядок совпадает с константами цвета в `ui/canvas`: индекс роли
/// и есть значение, которое принимает канвас.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorRole {
    #[default]
    Normal,
    Dim,
    Bright,
    Frame,
    Accent,
    Good,
    Alert,
    Selected,
    SelectedDim,
}

pub const COLOR_ROLE_COUNT: usize = 9;

impl ColorRole {
    pub const ALL: [Self; COLOR_ROLE_COUNT] = [
        Self::Normal,
        Self::Dim,
        Self::Bright,
        Self::Frame,
        Self::Accent,
        Self::Good,
        Self::Alert,
        Self::Selected,
        Self::SelectedDim,
    ];

    /// Индекс роли: он же индекс в [`Palette::roles`].
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Имя роли в настройках: файл читает человек, поэтому слово, а не индекс.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Dim => "dim",
            Self::Bright => "bright",
            Self::Frame => "frame",
            Self::Accent => "accent",
            Self::Good => "good",
            Self::Alert => "alert",
            Self::Selected => "selected",
            Self::SelectedDim => "selected_dim",
        }
    }
}

/// Роль по имени из настроек. Неизвестное имя — `None`, и вызывающий оставляет
/// роль такой, какой её дала тема.
pub fn role_by_name(name: &str) -> Option<ColorRole> {
    ColorRole::ALL.into_iter().find(|role| role.name() == name)
}

// ---------------------------------------------------------------------------
// 16-цветная палитра консоли
// ---------------------------------------------------------------------------

/// Стандартные цвета консоли в порядке атрибута: биты blue/green/red/intensity.
/// Таблица нужна дважды: как запасной вариант для RGB-темы в терминале без VT и
/// как основа для пользовательского цвета в настройках.
pub const VGA_RGB: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 128],
    [0, 128, 0],
    [0, 128, 128],
    [128, 0, 0],
    [128, 0, 128],
    [128, 128, 0],
    [192, 192, 192],
    [128, 128, 128],
    [0, 0, 255],
    [0, 255, 0],
    [0, 255, 255],
    [255, 0, 0],
    [255, 0, 255],
    [255, 255, 0],
    [255, 255, 255],
];

pub const COLOR_NAMES: [&str; 16] = [
    "black",
    "blue",
    "green",
    "cyan",
    "red",
    "magenta",
    "yellow",
    "lightgray",
    "gray",
    "brightblue",
    "brightgreen",
    "brightcyan",
    "brightred",
    "brightmagenta",
    "brightyellow",
    "white",
];

/// Индекс цвета по имени. Пара привычных синонимов: `darkgray` — это `gray`,
/// `brown` — тёмный жёлтый.
pub fn color_index_by_name(name: &str) -> Option<u8> {
    if let Some(index) = COLOR_NAMES.iter().position(|&entry| entry == name) {
        return Some(index as u8);
    }
    match name {
        "darkgray" | "darkgrey" => Some(8),
        "grey" => Some(7),
        "brown" => Some(6),
        _ => None,
    }
}

fn hex_digit(symbol: u8) -> Option<u8> {
    match symbol {
        b'0'..=b'9' => Some(symbol - b'0'),
        b'a'..=b'f' => Some(symbol - b'a' + 10),
        b'A'..=b'F' => Some(symbol - b'A' + 10),
        _ => None,
    }
}

/// Ближайший цвет палитры: нужен, чтобы RGB-тема работала и без VT. Сравнение
/// по сумме квадратов разностей каналов.
pub fn nearest_vga_color(rgb: [u8; 3]) -> u8 {
    let mut best = 7u8;
    let mut best_gap: i64 = -1;
    for (index, entry) in VGA_RGB.iter().enumerate() {
        let dr = i64::from(rgb[0]) - i64::from(entry[0]);
        let dg = i64::from(rgb[1]) - i64::from(entry[1]);
        let db = i64::from(rgb[2]) - i64::from(entry[2]);
        let gap = dr * dr + dg * dg + db * db;
        if best_gap < 0 || gap < best_gap {
            best_gap = gap;
            best = index as u8;
        }
    }
    best
}

/// Цвет из настроек: имя палитры или `#rgb` / `#rrggbb`.
///
/// Возвращает индекс палитры и точные байты. `None` означает, что значение не
/// разобрано: поле настроек считается испорченным, роль остаётся как в теме.
pub fn parse_color_value(text: &str) -> Option<(u8, [u8; 3])> {
    if text.is_empty() {
        return None;
    }
    if let Some(hex) = text.strip_prefix('#') {
        if hex.len() != 3 && hex.len() != 6 {
            return None;
        }
        let step = hex.len() / 3;
        let bytes = hex.as_bytes();
        let mut value = [0u8; 3];
        for channel in 0..3 {
            let mut parsed: u32 = 0;
            for digit in 0..step {
                let nibble = hex_digit(bytes[channel * step + digit])?;
                parsed = parsed * 16 + u32::from(nibble);
            }
            // `#rgb` — это `#rrggbb`: одиночная цифра растягивается.
            value[channel] = if step == 1 {
                (parsed * 17) as u8
            } else {
                parsed as u8
            };
        }
        return Some((nearest_vga_color(value), value));
    }
    let named = color_index_by_name(text)?;
    Some((named, VGA_RGB[usize::from(named)]))
}

// ---------------------------------------------------------------------------
// Темы
// ---------------------------------------------------------------------------

/// Цвет роли: индекс палитры для консольного вывода и тройка байт для VT.
/// Поле `bg` есть только у выбранных ролей: подсветке нужен фон, остальным
/// хватает фона терминала.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoleColor {
    pub fg: u8,
    pub bg: u8,
    pub fg_rgb: [u8; 3],
    pub bg_rgb: [u8; 3],
}

impl Default for RoleColor {
    fn default() -> Self {
        Self {
            fg: 7,
            bg: 0,
            fg_rgb: [192, 192, 192],
            bg_rgb: [0, 0, 0],
        }
    }
}

impl RoleColor {
    pub fn set_foreground(&mut self, index: u8) {
        self.fg = index;
        self.fg_rgb = VGA_RGB[usize::from(index)];
    }

    pub fn set_background(&mut self, index: u8) {
        self.bg = index;
        self.bg_rgb = VGA_RGB[usize::from(index)];
    }

    /// Пользовательский цвет приходит готовой тройкой: индекс палитры уже
    /// подобран как ближайший, а сами байты терять нельзя.
    pub fn set_foreground_rgb(&mut self, index: u8, rgb: [u8; 3]) {
        self.fg = index;
        self.fg_rgb = rgb;
    }

    pub fn set_background_rgb(&mut self, index: u8, rgb: [u8; 3]) {
        self.bg = index;
        self.bg_rgb = rgb;
    }
}

/// Палитра ролей. `rgb` — признак того, что тема задана тройками и терминал
/// умеет VT; иначе выводится индекс палитры.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub roles: [RoleColor; COLOR_ROLE_COUNT],
    pub rgb: bool,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            roles: [RoleColor::default(); COLOR_ROLE_COUNT],
            rgb: false,
        }
    }
}

/// Встроенная тема. У 16-цветных `rgb_fg` не заполнен, у RGB-тем — тройки по
/// ролям, и тогда `rgb` включается; индекс палитры для них всё равно считается,
/// чтобы был запасной вариант без VT.
#[derive(Clone, Copy, Debug)]
pub struct ThemeDef {
    pub name: &'static str,
    pub title: &'static str,
    pub fg: [u8; COLOR_ROLE_COUNT],
    pub rgb_fg: [[u8; 3]; COLOR_ROLE_COUNT],
    pub rgb: bool,
}

const fn plain_theme(
    name: &'static str,
    title: &'static str,
    fg: [u8; COLOR_ROLE_COUNT],
) -> ThemeDef {
    ThemeDef {
        name,
        title,
        fg,
        rgb_fg: [[0, 0, 0]; COLOR_ROLE_COUNT],
        rgb: false,
    }
}

const FG_SLATE: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 11, 14, 10, 12, 15, 7];
const FG_MONO: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 7, 15, 15, 15, 15, 7];
const FG_AMBER: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 6, 14, 6, 12, 15, 7];
const FG_MOSS: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 2, 10, 10, 12, 15, 7];
const FG_VIOLET: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 5, 13, 10, 12, 15, 7];
const FG_ICE: [u8; COLOR_ROLE_COUNT] = [7, 8, 15, 9, 11, 10, 12, 15, 7];

/// RGB-темы: акцент и рамка заданы тройками, поэтому их вид зависит от
/// терминала, а не от палитры консоли.
pub const THEMES: [ThemeDef; 9] = [
    plain_theme("slate", "Slate", FG_SLATE),
    plain_theme("mono", "Mono", FG_MONO),
    plain_theme("amber", "Amber", FG_AMBER),
    plain_theme("moss", "Moss", FG_MOSS),
    plain_theme("violet", "Violet", FG_VIOLET),
    plain_theme("ice", "Ice", FG_ICE),
    ThemeDef {
        name: "neon",
        title: "Neon (RGB)",
        fg: FG_SLATE,
        rgb_fg: [
            [224, 224, 232],
            [104, 104, 120],
            [255, 255, 255],
            [0, 220, 220],
            [255, 64, 200],
            [0, 255, 140],
            [255, 80, 80],
            [255, 255, 255],
            [96, 96, 112],
        ],
        rgb: true,
    },
    ThemeDef {
        name: "sunset",
        title: "Sunset (RGB)",
        fg: FG_SLATE,
        rgb_fg: [
            [236, 220, 208],
            [128, 104, 96],
            [255, 245, 235],
            [196, 112, 60],
            [255, 170, 80],
            [160, 220, 140],
            [255, 96, 96],
            [255, 240, 220],
            [112, 72, 56],
        ],
        rgb: true,
    },
    ThemeDef {
        name: "forest",
        title: "Forest (RGB)",
        fg: FG_SLATE,
        rgb_fg: [
            [214, 226, 214],
            [96, 112, 96],
            [240, 255, 240],
            [64, 160, 96],
            [190, 230, 120],
            [120, 230, 160],
            [255, 110, 110],
            [245, 255, 245],
            [64, 96, 72],
        ],
        rgb: true,
    },
];

pub const THEME_COUNT: usize = THEMES.len();

/// Тело подсветки: без фона выбранная строка не читается, поэтому у двух ролей
/// фон синий во всех темах.
pub const THEME_BG_NORMAL: u8 = 0;
pub const THEME_BG_SELECTED: u8 = 1;

fn theme_at(index: usize) -> &'static ThemeDef {
    THEMES.get(index).unwrap_or(&THEMES[0])
}

pub fn theme_name(index: usize) -> &'static str {
    theme_at(index).name
}

pub fn theme_title(index: usize) -> &'static str {
    theme_at(index).title
}

pub fn is_rgb_theme(index: usize) -> bool {
    THEMES.get(index).is_some_and(|theme| theme.rgb)
}

/// Индекс темы по имени из настроек; `None` — такой темы нет.
pub fn theme_index_by_name(name: &str) -> Option<usize> {
    THEMES.iter().position(|theme| theme.name == name)
}

/// Клавиша темы листает список по кругу, поэтому с последней темы попадаешь на
/// первую — и наоборот.
pub fn next_theme_index(index: usize, delta: i32) -> usize {
    let count = THEME_COUNT as i64;
    let mut value = index as i64 + i64::from(delta);
    while value < 0 {
        value += count;
    }
    (value % count) as usize
}

pub fn make_palette(theme_index: usize) -> Palette {
    let theme = theme_at(theme_index);
    let mut palette = Palette {
        rgb: theme.rgb,
        ..Palette::default()
    };
    for role in ColorRole::ALL {
        let color = &mut palette.roles[role.index()];
        if theme.rgb {
            color.fg_rgb = theme.rgb_fg[role.index()];
            color.fg = nearest_vga_color(color.fg_rgb);
        } else {
            color.set_foreground(theme.fg[role.index()]);
        }
        let background = if matches!(role, ColorRole::Selected | ColorRole::SelectedDim) {
            THEME_BG_SELECTED
        } else {
            THEME_BG_NORMAL
        };
        color.set_background(background);
    }
    palette
}

/// Пользовательский цвет из `theme.colors`: имя роли и значение. Суффикс `_bg`
/// после имени меняет фон роли, иначе меняется цвет знака. Неизвестная роль или
/// негодное значение — `false`, тема остаётся нетронутой.
pub fn apply_color_override(palette: &mut Palette, key: &str, value: &str) -> bool {
    let (background, role_key) = match key.strip_suffix("_bg") {
        Some(stripped) if !stripped.is_empty() => (true, stripped),
        _ => (false, key),
    };
    let Some(role) = role_by_name(role_key) else {
        return false;
    };
    let Some((index, rgb)) = parse_color_value(value) else {
        return false;
    };

    let color = &mut palette.roles[role.index()];
    if background {
        color.set_background_rgb(index, rgb);
    } else {
        color.set_foreground_rgb(index, rgb);
    }
    true
}

// ---------------------------------------------------------------------------
// Полосы прогресса и громкости
// ---------------------------------------------------------------------------

/// Набор символов полосы. Разделители называются по виду: блоки, решётки,
/// линии, тени и точки. Клеток в полосе — сколько дали, поэтому все наборы
/// рисуются одинаково, а различаются только знаком.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarStyle {
    #[default]
    Blocks,
    Ascii,
    Lines,
    Shades,
    Dots,
}

pub const BAR_STYLE_COUNT: usize = 5;

impl BarStyle {
    pub const ALL: [Self; BAR_STYLE_COUNT] = [
        Self::Blocks,
        Self::Ascii,
        Self::Lines,
        Self::Shades,
        Self::Dots,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::Ascii => "ascii",
            Self::Lines => "lines",
            Self::Shades => "shades",
            Self::Dots => "dots",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Blocks => "Blocks",
            Self::Ascii => "ASCII",
            Self::Lines => "Lines",
            Self::Shades => "Shades",
            Self::Dots => "Dots",
        }
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.name() == name)
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&style| style == self)
            .unwrap_or_default();
        Self::ALL[(index + 1) % BAR_STYLE_COUNT]
    }
}

/// Знак заполнения пары. Восьмые доли есть только у блоков: у остальных наборов
/// граница полосы ставится целой клеткой.
pub const fn bar_fill_glyph(style: BarStyle) -> char {
    match style {
        BarStyle::Blocks => '█',
        BarStyle::Ascii => '=',
        BarStyle::Lines => '━',
        BarStyle::Shades => '▓',
        BarStyle::Dots => '●',
    }
}

/// Заполнение шкалы громкости: у блоков оно мягче прогресса (`▓` вместо `█`),
/// чтобы шкала не спорила с полосой трека.
pub const fn bar_volume_fill_glyph(style: BarStyle) -> char {
    match style {
        BarStyle::Blocks => '▓',
        BarStyle::Ascii => '=',
        BarStyle::Lines => '━',
        BarStyle::Shades => '▒',
        BarStyle::Dots => '●',
    }
}

pub const fn bar_empty_glyph(style: BarStyle) -> char {
    match style {
        BarStyle::Blocks => '░',
        BarStyle::Ascii => '-',
        BarStyle::Lines => '─',
        BarStyle::Shades => '░',
        BarStyle::Dots => '○',
    }
}

// ---------------------------------------------------------------------------
// Компоновка и обложка
// ---------------------------------------------------------------------------

/// Компактный режим убирает обложку и строку названия, широкий отдаёт левой
/// колонке больше места. Обычный — как было.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutMode {
    #[default]
    Normal,
    Compact,
    Wide,
}

pub const LAYOUT_MODE_COUNT: usize = 3;

impl LayoutMode {
    pub const ALL: [Self; LAYOUT_MODE_COUNT] = [Self::Normal, Self::Compact, Self::Wide];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
            Self::Wide => "wide",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Compact => "Compact",
            Self::Wide => "Wide",
        }
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|&mode| mode == self)
            .unwrap_or_default();
        Self::ALL[(index + 1) % LAYOUT_MODE_COUNT]
    }
}

/// Масштаб обложки в процентах от области: 100 — обложка занимает её всю.
pub const MIN_ART_SCALE: i32 = 40;
pub const MAX_ART_SCALE: i32 = 200;
pub const ART_SCALE_STEP: i32 = 10;

pub fn clamp_art_scale(scale: i32) -> i32 {
    scale.clamp(MIN_ART_SCALE, MAX_ART_SCALE)
}

pub fn next_art_scale(scale: i32, steps: i32) -> i32 {
    clamp_art_scale(scale + steps * ART_SCALE_STEP)
}

/// Размер обложки внутри области при выбранном масштабе. Область не
/// растягивается: масштаб больше 100 выходит за её край и обрезается при отрисовке.
pub fn scaled_art_size(size: i32, scale: i32) -> i32 {
    if size <= 0 {
        return 0;
    }
    (size * clamp_art_scale(scale) / 100).max(1)
}

/// Скорость вращения анимированной обложки в процентах: 100 — один кадр за
/// 160 мс, то есть оборот из шестнадцати кадров чуть дольше двух секунд.
pub const MIN_ART_SPEED: i32 = 20;
pub const MAX_ART_SPEED: i32 = 300;
pub const ART_SPEED_STEP: i32 = 20;

pub fn clamp_art_speed(speed: i32) -> i32 {
    speed.clamp(MIN_ART_SPEED, MAX_ART_SPEED)
}

pub fn next_art_speed(speed: i32, steps: i32) -> i32 {
    clamp_art_speed(speed + steps * ART_SPEED_STEP)
}

/// Сколько миллисекунд держится один кадр при этой скорости. Нижняя граница
/// держит анимацию в пределах частоты кадров экрана.
pub fn art_frame_ms(speed: i32) -> i64 {
    i64::from((160 * 100 / clamp_art_speed(speed)).max(16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_resolve_and_cycle() {
        // Тем должно быть не меньше четырёх: иначе клавиша листания бессмысленна.
        const { assert!(THEME_COUNT >= 4) };
        assert_eq!(theme_index_by_name("slate"), Some(0));
        assert_eq!(theme_index_by_name("mono"), Some(1));
        assert_eq!(theme_index_by_name("nope"), None);

        // Клавиша листает список по кругу в обе стороны.
        assert_eq!(next_theme_index(THEME_COUNT - 1, 1), 0);
        assert_eq!(next_theme_index(0, -1), THEME_COUNT - 1);
        assert_eq!(next_theme_index(0, THEME_COUNT as i32 + 2), 2);

        // Имена и подписи тем непусты и уникальны: их видно в справке и настройках.
        for (index, theme) in THEMES.iter().enumerate() {
            assert!(!theme.name.is_empty());
            assert!(!theme.title.is_empty());
            for other in &THEMES[index + 1..] {
                assert_ne!(theme.name, other.name);
            }
        }
        // Индекс вне списка прижимается к первой теме.
        assert_eq!(theme_name(999), "slate");
        assert_eq!(theme_title(999), theme_title(0));
    }

    #[test]
    fn palette_comes_from_theme() {
        let slate = make_palette(0);
        assert!(!slate.rgb);
        assert_eq!(slate.roles[ColorRole::Frame.index()].fg, 11);
        // Подсветка выбранного всегда с синим фоном, иначе строка не читается.
        assert_eq!(slate.roles[ColorRole::Selected.index()].bg, 1);
        assert_eq!(slate.roles[ColorRole::SelectedDim.index()].bg, 1);
        assert_eq!(slate.roles[ColorRole::Normal.index()].bg, 0);

        // У всех ролей цвет палитры и RGB-тройка согласованы.
        for color in slate.roles {
            assert!(color.fg < 16);
            assert_eq!(color.fg_rgb[0], VGA_RGB[usize::from(color.fg)][0]);
        }

        // RGB-тема включает режим тройки и остаётся рабочей для консольной палитры.
        let neon_index = theme_index_by_name("neon").expect("тема neon есть в списке");
        assert!(is_rgb_theme(neon_index));
        assert!(!is_rgb_theme(0));
        let neon = make_palette(neon_index);
        assert!(neon.rgb);
        assert!(neon.roles[ColorRole::Accent.index()].fg < 16);
    }

    #[test]
    fn colors_parse_from_names_and_hex() {
        let (index, rgb) = parse_color_value("brightcyan").expect("имя палитры разбирается");
        assert_eq!(index, 11);
        assert_eq!(rgb[0], 0);
        assert_eq!(rgb[2], 255);

        let (index, rgb) = parse_color_value("#3366cc").expect("hex разбирается");
        assert_eq!(rgb, [0x33, 0x66, 0xcc]);
        assert!(index < 16);

        // Короткая запись растягивается до полной.
        let (_, rgb) = parse_color_value("#f80").expect("hex из трёх цифр разбирается");
        assert_eq!(rgb, [255, 0x88, 0]);

        assert_eq!(parse_color_value(""), None);
        assert_eq!(parse_color_value("nope"), None);
        assert_eq!(parse_color_value("#12345"), None);
        assert_eq!(parse_color_value("#gg0011"), None);
        assert_eq!(parse_color_value("#"), None);
        // Привычные синонимы тоже работают.
        assert_eq!(parse_color_value("brown").map(|(index, _)| index), Some(6));
    }

    #[test]
    fn override_touches_only_the_named_role() {
        let original = make_palette(0);
        let mut palette = original.clone();

        assert!(apply_color_override(&mut palette, "frame", "#102030"));
        assert_eq!(palette.roles[ColorRole::Frame.index()].fg_rgb[0], 0x10);
        assert!(apply_color_override(
            &mut palette,
            "selected_bg",
            "brightyellow"
        ));
        assert_eq!(palette.roles[ColorRole::Selected.index()].bg, 14);

        // Соседняя роль и цвет знака выбранной не тронуты.
        assert_eq!(
            palette.roles[ColorRole::Selected.index()].fg,
            original.roles[ColorRole::Selected.index()].fg
        );
        assert_eq!(
            palette.roles[ColorRole::Accent.index()].fg,
            original.roles[ColorRole::Accent.index()].fg
        );

        assert!(!apply_color_override(&mut palette, "nope", "red"));
        assert!(!apply_color_override(&mut palette, "frame", "nope"));
        assert!(!apply_color_override(&mut palette, "_bg", "red"));
        // Ключ с суффиксом, но без имени роли.
        assert!(!apply_color_override(&mut palette, "nope_bg", "red"));
    }

    #[test]
    fn bar_style_changes_glyphs() {
        assert_eq!(BarStyle::by_name("dots"), Some(BarStyle::Dots));
        assert_eq!(BarStyle::by_name("nope"), None);
        assert_eq!(BarStyle::Ascii.name(), "ascii");
        assert_eq!(BarStyle::Dots.next(), BarStyle::Blocks);
        assert_eq!(BAR_STYLE_COUNT, 5);
    }

    #[test]
    fn layout_modes_rearrange_and_cycle() {
        assert_eq!(LayoutMode::by_name("compact"), Some(LayoutMode::Compact));
        assert_eq!(LayoutMode::by_name("nope"), None);
        assert_eq!(LayoutMode::Wide.next(), LayoutMode::Normal);
        assert_eq!(LayoutMode::Wide.name(), "wide");
        assert_eq!(LayoutMode::Compact.title(), "Compact");
    }

    #[test]
    fn art_scale_clamps_and_scales() {
        assert_eq!(clamp_art_scale(0), MIN_ART_SCALE);
        assert_eq!(clamp_art_scale(500), MAX_ART_SCALE);
        assert_eq!(clamp_art_scale(120), 120);
        assert_eq!(next_art_scale(100, 1), 110);
        assert_eq!(next_art_scale(100, -1), 90);
        assert_eq!(next_art_scale(MAX_ART_SCALE, 4), MAX_ART_SCALE);
        assert_eq!(next_art_scale(MIN_ART_SCALE, -4), MIN_ART_SCALE);

        assert_eq!(scaled_art_size(100, 100), 100);
        assert_eq!(scaled_art_size(100, 50), 50);
        assert_eq!(scaled_art_size(100, 200), 200);
        assert_eq!(scaled_art_size(1, 40), 1);
        assert_eq!(scaled_art_size(0, 100), 0);
    }

    #[test]
    fn art_speed_clamps_and_sets_frame_time() {
        assert_eq!(clamp_art_speed(0), MIN_ART_SPEED);
        assert_eq!(clamp_art_speed(999), MAX_ART_SPEED);
        assert_eq!(next_art_speed(100, 1), 120);
        assert_eq!(next_art_speed(100, -1), 80);
        assert_eq!(next_art_speed(MAX_ART_SPEED, 5), MAX_ART_SPEED);
        assert_eq!(next_art_speed(MIN_ART_SPEED, -5), MIN_ART_SPEED);

        // 100 % — 160 мс на кадр, дальше время кадра обратно пропорционально скорости.
        assert_eq!(art_frame_ms(100), 160);
        assert_eq!(art_frame_ms(200), 80);
        assert_eq!(art_frame_ms(50), 320);
        assert_eq!(art_frame_ms(MIN_ART_SPEED), 800);
    }
}
