//! Настройки, которые переживают перезапуск: громкость, последний трек и
//! позиция, пути к музыке, тексту и арту, режим и сдвиги текста, оформление,
//! сеть, очередь и источники. Формат версионирован, старые файлы мигрируют.
//!
//! Порт `src/core/config.h`. Чтение терпимое: поле с чужим типом не повод
//! отказаться от всего файла, а битый файл — не повод ронять запуск. Поэтому
//! разбор идёт по секциям через `serde_json::Value`, а не одним `from_value`:
//! так же, как в C++, каждое поле проверяется отдельно.
//!
//! `serde`-производные здесь не помогают: `"center": "yes"` должен быть
//! проигнорирован, а не превратиться в ошибку разбора всего конфига.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use thiserror::Error;

use crate::appearance::{
    BarStyle, LayoutMode, apply_color_override, clamp_art_scale, clamp_art_speed, make_palette,
    theme_index_by_name,
};
use crate::json::{
    get_bool, get_int, get_string, get_string_or, number, object, section, text, value_int,
};
use crate::lyrics::{clamp_lyric_offset, clamp_visible_lyric_lines, parse_lyrics_mode};
use crate::net_config::{NetConfig, read_net_config, write_net_config};
use crate::queue::{Queue, read_queue_json, write_queue_json};

/// Версия формата, которую пишет программа. Файл с большей версией читается,
/// но перезаписывать его нельзя: в нём могут быть поля, которых мы не знаем.
pub const CONFIG_VERSION: i64 = 7;

/// Предел числа сохранённых сдвигов текста: файл не должен расти бесконечно,
/// даже если пользователь прошёл сотни треков.
pub const MAX_STORED_LYRIC_OFFSETS: usize = 1000;

/// Предел числа пользовательских цветов: ролей девять, по две на роль,
/// остальное — запас на будущие роли.
pub const MAX_STORED_THEME_COLORS: usize = 32;

/// Позиция у самого конца не запоминается: хвост в пять секунд — тот же запас,
/// что у типичных плееров.
pub const RESUME_TAIL_MS: i64 = 5000;

/// LRCLIB ключей не требует: только включение. Кэш текстов общий, сетевой.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LrcLibConfig {
    pub enabled: bool,
}

impl Default for LrcLibConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Всё, что переживает перезапуск. Пути лежат строками: файл настроек может
/// открыть и отредактировать человек в любом редакторе.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Версия, прочитанная из файла. У нового файла — текущая.
    pub version: i64,
    /// Цель громкости 0–1000.
    pub volume: i32,
    /// Продолжать с сохранённой позиции.
    pub resume: bool,
    /// Последний трек.
    pub track: String,
    /// Позиция в этом треке, мс.
    pub position: i64,
    /// Папка или файл с музыкой.
    pub music: String,
    /// LRC.
    pub lyrics: String,
    /// ASCII-арт.
    pub art: String,
    /// Режим показа текста: `normal`, `lyrics`, `hidden`.
    pub lyrics_mode: String,
    /// Видимых строк текста.
    pub lyrics_lines: usize,
    /// Сдвиг текста для каждого трека: путь -> миллисекунды.
    pub lyrics_offsets: BTreeMap<String, i64>,
    /// Имя встроенной темы.
    pub theme: String,
    /// Пользовательские цвета: роль -> цвет.
    pub theme_colors: BTreeMap<String, String>,
    /// `normal`, `compact`, `wide`.
    pub layout_mode: String,
    /// `blocks`, `ascii`, `lines`, `shades`, `dots`.
    pub bar_style: String,
    /// Масштаб обложки 40–200 %.
    pub art_scale: i32,
    /// Скорость вращения обложки 20–300 %.
    pub art_speed: i32,
    /// Центрировать обложку и текст.
    pub center: bool,
    pub net: NetConfig,
    pub queue: Queue,
    pub lrclib: LrcLibConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            volume: 650,
            resume: true,
            track: String::new(),
            position: 0,
            music: String::new(),
            lyrics: String::new(),
            art: String::new(),
            lyrics_mode: "normal".to_owned(),
            lyrics_lines: 9,
            lyrics_offsets: BTreeMap::new(),
            theme: "slate".to_owned(),
            theme_colors: BTreeMap::new(),
            layout_mode: "normal".to_owned(),
            bar_style: "blocks".to_owned(),
            art_scale: 100,
            art_speed: 100,
            center: false,
            net: NetConfig::default(),
            queue: Queue::default(),
            lrclib: LrcLibConfig::default(),
        }
    }
}

/// Почему файл настроек не прочитан.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("настройки не разобраны: {0}")]
    Json(#[from] serde_json::Error),
    #[error("корень настроек должен быть объектом")]
    NotObject,
}

/// Пустой файл и отсутствие файла — не ошибка: просто настройки по умолчанию.
/// Битая конфигурация возвращает ошибку, и вызывающий оставляет свои значения.
pub fn parse_config(text: &str) -> Result<Config, ConfigError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(Config::default());
    }

    let mut root: Value = serde_json::from_str(text)?;
    if !root.is_object() {
        return Err(ConfigError::NotObject);
    }

    let defaults = Config::default();
    let mut result = Config {
        version: get_int(&root, "version", 0),
        ..Config::default()
    };

    if result.version > CONFIG_VERSION {
        // Файл записан более новой версией программы. Знакомые поля читаются,
        // но перезаписывать такой файл нельзя — это решает вызывающий код.
    } else {
        migrate_config(&mut root, result.version);
        result.version = CONFIG_VERSION;
    }

    result.volume = get_int(&root, "volume", i64::from(defaults.volume)).clamp(0, 1000) as i32;
    result.resume = get_bool(&root, "resume", defaults.resume);

    if let Some(session) = section(&root, "session") {
        result.track = get_string(session, "track");
        result.position = get_int(session, "position", 0).max(0);
    }
    if let Some(paths) = section(&root, "paths") {
        result.music = get_string(paths, "music");
        result.lyrics = get_string(paths, "lyrics");
        result.art = get_string(paths, "art");
    }
    if let Some(lyrics) = section(&root, "lyrics") {
        let mode = get_string_or(lyrics, "mode", &defaults.lyrics_mode);
        result.lyrics_mode = if parse_lyrics_mode(&mode).is_some() {
            mode
        } else {
            defaults.lyrics_mode.clone()
        };
        let lines = usize::try_from(get_int(lyrics, "lines", 9)).unwrap_or_default();
        result.lyrics_lines = clamp_visible_lyric_lines(lines);

        if let Some(offsets) = lyrics.get("offsets").and_then(Value::as_object) {
            for (key, value) in offsets {
                if key.is_empty() || !value.is_number() {
                    continue;
                }
                if result.lyrics_offsets.len() >= MAX_STORED_LYRIC_OFFSETS {
                    break;
                }
                let offset = clamp_lyric_offset(value_int(value, 0));
                if offset != 0 {
                    result.lyrics_offsets.insert(key.clone(), offset);
                }
            }
        }
    }
    if let Some(theme) = section(&root, "theme") {
        let name = get_string_or(theme, "name", &defaults.theme);
        result.theme = if theme_index_by_name(&name).is_some() {
            name
        } else {
            defaults.theme.clone()
        };

        if let Some(colors) = theme.get("colors").and_then(Value::as_object) {
            for (key, value) in colors {
                let Some(color) = value.as_str() else {
                    continue;
                };
                if key.is_empty() {
                    continue;
                }
                if result.theme_colors.len() >= MAX_STORED_THEME_COLORS {
                    break;
                }
                // Проверка та же, что при применении: имя роли и цвет из имени
                // или `#rrggbb`. Мусор в файле не должен ломать оформление.
                let mut probe = make_palette(0);
                if apply_color_override(&mut probe, key, color) {
                    result.theme_colors.insert(key.clone(), color.to_owned());
                }
            }
        }
    }
    if let Some(view) = section(&root, "view") {
        let layout = get_string_or(view, "layout", &defaults.layout_mode);
        result.layout_mode = if LayoutMode::by_name(&layout).is_some() {
            layout
        } else {
            defaults.layout_mode.clone()
        };

        let bars = get_string_or(view, "bars", &defaults.bar_style);
        result.bar_style = if BarStyle::by_name(&bars).is_some() {
            bars
        } else {
            defaults.bar_style.clone()
        };

        result.art_scale = clamp_art_scale(get_int(view, "artScale", 100) as i32);
        result.art_speed = clamp_art_speed(get_int(view, "artSpeed", 100) as i32);
        result.center = get_bool(view, "center", false);
    }

    result.net = read_net_config(&root);
    result.queue = read_queue_json(&root);
    result.lrclib = read_lrclib_config(&root);

    Ok(result)
}

/// Версия в файле всегда текущая: миграции уже применены при чтении.
pub fn write_config(config: &Config) -> String {
    let mut root = Map::new();
    root.insert("version".to_owned(), number(CONFIG_VERSION));
    root.insert(
        "volume".to_owned(),
        number(i64::from(config.volume.clamp(0, 1000))),
    );
    root.insert("resume".to_owned(), Value::Bool(config.resume));

    root.insert(
        "session".to_owned(),
        object([
            ("track", text(&config.track)),
            ("position", number(config.position.max(0))),
        ]),
    );
    root.insert(
        "paths".to_owned(),
        object([
            ("music", text(&config.music)),
            ("lyrics", text(&config.lyrics)),
            ("art", text(&config.art)),
        ]),
    );

    let lyrics_mode = if parse_lyrics_mode(&config.lyrics_mode).is_some() {
        config.lyrics_mode.as_str()
    } else {
        "normal"
    };
    let mut offsets = Map::new();
    for (key, value) in &config.lyrics_offsets {
        let offset = clamp_lyric_offset(*value);
        if key.is_empty() || offset == 0 {
            continue;
        }
        offsets.insert(key.clone(), number(offset));
    }
    root.insert(
        "lyrics".to_owned(),
        object([
            ("mode", text(lyrics_mode)),
            (
                "lines",
                number(i64::try_from(clamp_visible_lyric_lines(config.lyrics_lines)).unwrap_or(9)),
            ),
            ("offsets", Value::Object(offsets)),
        ]),
    );

    let theme_name = if theme_index_by_name(&config.theme).is_some() {
        config.theme.as_str()
    } else {
        "slate"
    };
    let mut colors = Map::new();
    for (key, value) in &config.theme_colors {
        // Пишем только то, что потом применится: иначе файл копил бы мусор.
        let mut probe = make_palette(0);
        if apply_color_override(&mut probe, key, value) {
            colors.insert(key.clone(), text(value));
        }
    }
    root.insert(
        "theme".to_owned(),
        object([
            ("name", text(theme_name)),
            ("colors", Value::Object(colors)),
        ]),
    );

    let layout = LayoutMode::by_name(&config.layout_mode).map_or("normal", |mode| mode.name());
    let bars = BarStyle::by_name(&config.bar_style).map_or("blocks", |style| style.name());
    root.insert(
        "view".to_owned(),
        object([
            ("layout", text(layout)),
            ("bars", text(bars)),
            (
                "artScale",
                number(i64::from(clamp_art_scale(config.art_scale))),
            ),
            (
                "artSpeed",
                number(i64::from(clamp_art_speed(config.art_speed))),
            ),
            ("center", Value::Bool(config.center)),
        ]),
    );

    root.insert("net".to_owned(), write_net_config(&config.net));
    root.insert("queue".to_owned(), write_queue_json(&config.queue));
    root.insert(
        "sources".to_owned(),
        object([(
            "lrclib",
            object([("enabled", Value::Bool(config.lrclib.enabled))]),
        )]),
    );

    // Файл читает человек, поэтому он многострочный и с переводом строки в
    // конце. Сериализация `Value` не падает; запасная ветка — на всякий случай.
    let mut output =
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_else(|_| String::from("{}"));
    output.push('\n');
    output
}

/// Позиция у самого конца трека не запоминается: иначе следующий запуск сразу
/// упирается в конец. `tail_ms` — запас до конца.
pub fn resume_position(position: i64, duration: i64, tail_ms: i64) -> i64 {
    if position <= 0 {
        return 0;
    }
    if duration > 0 && position >= duration - tail_ms {
        return 0;
    }
    position
}

/// Версия 0 — черновой файл без поля `version`: громкость в процентах, позиция
/// в секундах, пути лежат в корне. Приводит дерево к текущему виду.
fn migrate_draft_config(root: &mut Value) {
    let Some(object) = root.as_object_mut() else {
        return;
    };

    let volume = object
        .get("volume")
        .and_then(Value::as_f64)
        .map(|percent| (percent.round().clamp(0.0, 100.0) * 10.0) as i64);

    let mut session = Map::new();
    if let Some(track) = object.get("track").and_then(Value::as_str) {
        session.insert("track".to_owned(), text(track));
    }
    if let Some(seconds) = object.get("positionSeconds").and_then(Value::as_f64) {
        session.insert(
            "position".to_owned(),
            number((seconds.round() * 1000.0) as i64),
        );
    }

    let mut paths = Map::new();
    for key in ["music", "lyrics", "art"] {
        if let Some(value) = object.get(key).and_then(Value::as_str) {
            paths.insert(key.to_owned(), text(value));
        }
    }

    object.insert("session".to_owned(), Value::Object(session));
    object.insert("paths".to_owned(), Value::Object(paths));
    if let Some(volume) = volume {
        object.insert("volume".to_owned(), number(volume));
    }
    // Черновой формат соответствует версии 1: следующие шаги миграции
    // (1 → 2, поля текста) должны пройти и для него.
    object.insert("version".to_owned(), number(1));
}

/// Шаги идут по одной версии за раз, поэтому старый файл проходит все
/// миграции. Новые секции в старом файле просто отсутствуют и получают
/// значения по умолчанию при чтении — переписывать дерево не нужно.
fn migrate_config(root: &mut Value, from: i64) {
    // Отрицательная версия — тоже «черновик»: иначе цикл мог бы крутиться
    // миллиард раз на испорченном числе.
    let mut version = from.max(0);
    while version < CONFIG_VERSION {
        if version == 0 {
            migrate_draft_config(root);
        }
        version += 1;
    }
}

fn read_lrclib_config(root: &Value) -> LrcLibConfig {
    let defaults = LrcLibConfig::default();
    let Some(sources) = section(root, "sources") else {
        return defaults;
    };
    let Some(lrclib) = section(sources, "lrclib") else {
        return defaults;
    };
    LrcLibConfig {
        enabled: get_bool(lrclib, "enabled", defaults.enabled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::local_queue_item;

    #[test]
    fn roundtrip_keeps_paths_and_position() {
        let mut source = Config {
            volume: 430,
            resume: false,
            track: "C:\\Музыка\\Across \"the\" Sea.mp3".to_owned(),
            position: 73_456,
            music: "\\\\server\\share\\music".to_owned(),
            lyrics: "lyrics\\track.lrc".to_owned(),
            art: "ascii-art (3).txt".to_owned(),
            lyrics_mode: "lyrics".to_owned(),
            lyrics_lines: 13,
            ..Config::default()
        };
        source
            .lyrics_offsets
            .insert("C:\\Музыка\\track.mp3".to_owned(), -1200);
        source
            .lyrics_offsets
            .insert("\\\\server\\share\\b.mp3".to_owned(), 300);

        let text = write_config(&source);
        assert!(text.contains("\"version\": 7"));

        let parsed = parse_config(&text).expect("записанный конфиг разбирается");
        assert_eq!(parsed.version, CONFIG_VERSION);
        assert_eq!(parsed.volume, 430);
        assert!(!parsed.resume);
        assert_eq!(parsed.track, source.track);
        assert_eq!(parsed.position, 73_456);
        assert_eq!(parsed.music, source.music);
        assert_eq!(parsed.lyrics, source.lyrics);
        assert_eq!(parsed.art, source.art);
        assert_eq!(parsed.lyrics_mode, "lyrics");
        assert_eq!(parsed.lyrics_lines, 13);
        assert_eq!(parsed.lyrics_offsets.len(), 2);
        assert_eq!(
            parsed.lyrics_offsets.get("C:\\Музыка\\track.mp3"),
            Some(&-1200)
        );
        assert_eq!(
            parsed.lyrics_offsets.get("\\\\server\\share\\b.mp3"),
            Some(&300)
        );
    }

    #[test]
    fn clamps_and_filters_lyrics_settings() {
        let parsed = parse_config(
            "{\"version\": 2, \"lyrics\": {\"mode\": \"sideways\", \"lines\": 100, \
             \"offsets\": {\"a.mp3\": 999999, \"b.mp3\": -5, \"c.mp3\": \"x\", \"\": 700}}}",
        )
        .expect("конфиг разбирается");
        assert_eq!(parsed.lyrics_mode, "normal");
        assert_eq!(parsed.lyrics_lines, 15);
        assert_eq!(parsed.lyrics_offsets.len(), 2);
        assert_eq!(parsed.lyrics_offsets.get("a.mp3"), Some(&60_000));
        // Небольшие сдвиги сохраняются как есть.
        assert_eq!(parsed.lyrics_offsets.get("b.mp3"), Some(&-5));
        assert!(!parsed.lyrics_offsets.contains_key(""));
        assert!(!parsed.lyrics_offsets.contains_key("c.mp3"));

        // Нулевой сдвиг не пишется: запись означает «текст сдвинут».
        let mut written = Config::default();
        written.lyrics_offsets.insert("zero.mp3".to_owned(), 0);
        written.lyrics_offsets.insert("shift.mp3".to_owned(), -300);
        let text = write_config(&written);
        assert!(!text.contains("zero.mp3"));
        assert!(text.contains("shift.mp3"));
    }

    #[test]
    fn migrates_version_one_and_keeps_text_defaults() {
        let parsed = parse_config(
            "{\"version\": 1, \"volume\": 300, \"session\": {\"track\": \"C:\\\\a.mp3\", \"position\": 5}, \
             \"paths\": {\"lyrics\": \"l.lrc\"}}",
        )
        .expect("конфиг разбирается");
        assert_eq!(parsed.version, CONFIG_VERSION);
        assert_eq!(parsed.volume, 300);
        assert_eq!(parsed.track, "C:\\a.mp3");
        assert_eq!(parsed.position, 5);
        assert_eq!(parsed.lyrics, "l.lrc");
        assert_eq!(parsed.lyrics_mode, "normal");
        assert_eq!(parsed.lyrics_lines, 9);
        assert!(parsed.lyrics_offsets.is_empty());
    }

    #[test]
    fn defaults_on_empty_or_bom_only_file() {
        assert_eq!(
            parse_config("").expect("пустой файл разбирается"),
            Config::default()
        );
        let parsed = parse_config("\u{feff}\r\n\t ").expect("BOM-файл разбирается");
        assert_eq!(parsed.volume, 650);
        assert_eq!(parsed.position, 0);
        assert!(parsed.resume);
        assert_eq!(parsed.version, CONFIG_VERSION);
    }

    #[test]
    fn migrates_draft_version() {
        // Черновой файл без version: проценты, секунды и пути в корне.
        let parsed = parse_config(
            "{\"volume\": 65, \"positionSeconds\": 12, \"track\": \"C:\\\\a.mp3\", \"lyrics\": \"l.lrc\"}",
        )
        .expect("конфиг разбирается");
        assert_eq!(parsed.version, CONFIG_VERSION);
        assert_eq!(parsed.volume, 650);
        assert_eq!(parsed.position, 12_000);
        assert_eq!(parsed.track, "C:\\a.mp3");
        assert_eq!(parsed.lyrics, "l.lrc");
        assert!(parsed.resume);
    }

    #[test]
    fn keeps_newer_version_untouched() {
        let parsed = parse_config("{\"version\": 99, \"volume\": 300, \"unknown\": [1, 2]}")
            .expect("конфиг разбирается");
        assert_eq!(parsed.version, 99);
        assert_eq!(parsed.volume, 300);
        assert!(parsed.version > CONFIG_VERSION); // такой файл нельзя перезаписывать
    }

    #[test]
    fn clamps_volume_and_position() {
        let parsed =
            parse_config("{\"version\": 1, \"volume\": 5000, \"session\": {\"position\": -7}}")
                .expect("конфиг разбирается");
        assert_eq!(parsed.volume, 1000);
        assert_eq!(parsed.position, 0);

        let parsed = parse_config("{\"version\": 1, \"volume\": -20}").expect("конфиг разбирается");
        assert_eq!(parsed.volume, 0);
    }

    #[test]
    fn rejects_broken_json_without_touching_values() {
        let error = parse_config("{\"volume\": 300,").expect_err("битый JSON не разобран");
        assert!(!error.to_string().is_empty());

        let error = parse_config("[1, 2, 3]").expect_err("корень не объект");
        assert!(matches!(error, ConfigError::NotObject));
    }

    #[test]
    fn roundtrip_keeps_appearance() {
        let mut source = Config {
            theme: "moss".to_owned(),
            layout_mode: "compact".to_owned(),
            bar_style: "ascii".to_owned(),
            art_scale: 130,
            art_speed: 140,
            center: true,
            ..Config::default()
        };
        source
            .theme_colors
            .insert("frame".to_owned(), "#334455".to_owned());
        source
            .theme_colors
            .insert("selected_bg".to_owned(), "brightyellow".to_owned());

        let text = write_config(&source);
        assert!(text.contains("\"theme\""));
        assert!(text.contains("\"view\""));

        let parsed = parse_config(&text).expect("конфиг разбирается");
        assert_eq!(parsed.theme, "moss");
        assert_eq!(parsed.theme_colors.len(), 2);
        assert_eq!(
            parsed.theme_colors.get("frame").map(String::as_str),
            Some("#334455")
        );
        assert_eq!(
            parsed.theme_colors.get("selected_bg").map(String::as_str),
            Some("brightyellow")
        );
        assert_eq!(parsed.layout_mode, "compact");
        assert_eq!(parsed.bar_style, "ascii");
        assert_eq!(parsed.art_scale, 130);
        assert_eq!(parsed.art_speed, 140);
        assert!(parsed.center);
    }

    #[test]
    fn migrates_version_two_to_appearance_defaults() {
        let parsed = parse_config("{\"version\": 2, \"volume\": 400, \"lyrics\": {\"lines\": 7}}")
            .expect("конфиг разбирается");
        assert_eq!(parsed.version, CONFIG_VERSION);
        assert_eq!(parsed.volume, 400);
        assert_eq!(parsed.lyrics_lines, 7);
        // Оформление добавлено версией 3: старый файл получает значения по умолчанию.
        assert_eq!(parsed.theme, "slate");
        assert_eq!(parsed.layout_mode, "normal");
        assert_eq!(parsed.bar_style, "blocks");
        assert_eq!(parsed.art_scale, 100);
        assert_eq!(parsed.art_speed, 100);
        assert!(!parsed.center);
        assert!(parsed.theme_colors.is_empty());
    }

    #[test]
    fn ignores_unknown_appearance_values() {
        let parsed = parse_config(
            "{\"version\": 3, \"theme\": {\"name\": \"nope\", \"colors\": {\"frame\": \"nope\", \"nope\": \"red\",\
             \"accent\": \"#123456\"}}, \"view\": {\"layout\": \"zigzag\", \"bars\": \"nope\", \"artScale\": 9000,\
             \"artSpeed\": 9000, \"center\": \"yes\"}}",
        )
        .expect("конфиг разбирается");
        assert_eq!(parsed.theme, "slate");
        // Из трёх цветов уцелел только годный.
        assert_eq!(parsed.theme_colors.len(), 1);
        assert_eq!(
            parsed.theme_colors.get("accent").map(String::as_str),
            Some("#123456")
        );
        assert_eq!(parsed.layout_mode, "normal");
        assert_eq!(parsed.bar_style, "blocks");
        assert_eq!(parsed.art_scale, crate::appearance::MAX_ART_SCALE);
        assert_eq!(parsed.art_speed, crate::appearance::MAX_ART_SPEED);
        assert!(!parsed.center);
    }

    #[test]
    fn drops_broken_colors_on_write() {
        let mut source = Config {
            theme: "nope".to_owned(),
            ..Config::default()
        };
        source
            .theme_colors
            .insert("frame".to_owned(), "nope".to_owned());
        source
            .theme_colors
            .insert("nope".to_owned(), "red".to_owned());
        source
            .theme_colors
            .insert("nope_bg".to_owned(), "red".to_owned());
        source
            .theme_colors
            .insert("accent".to_owned(), "red".to_owned());

        let text = write_config(&source);
        assert!(text.contains("\"accent\": \"red\""));
        assert!(!text.contains("\"nope\": \"red\""));
        assert!(!text.contains("\"frame\": \"nope\""));
        // Неизвестная тема записывается как тема по умолчанию.
        assert!(text.contains("\"name\": \"slate\""));
    }

    #[test]
    fn reads_and_writes_net_section() {
        let parsed = parse_config(
            "{\"version\": 3, \"net\": {\"proxy\": \"http://127.0.0.1:40000\", \"retries\": 5, \
             \"connectTimeoutMs\": 7000, \"cacheLimitMb\": 512, \"userAgent\": \"SLMM/test\"}}",
        )
        .expect("конфиг разбирается");
        assert_eq!(parsed.net.proxy, "http://127.0.0.1:40000");
        assert_eq!(parsed.net.retries, 5);
        assert_eq!(parsed.net.connect_timeout_ms, 7000);
        assert_eq!(parsed.net.cache_limit_mb, 512);
        assert_eq!(parsed.net.user_agent, "SLMM/test");

        let written = write_config(&parsed);
        assert!(written.contains("\"proxy\": \"http://127.0.0.1:40000\""));
        assert!(written.contains("\"cacheLimitMb\": 512"));

        let again = parse_config(&written).expect("записанный конфиг разбирается");
        assert_eq!(again.net.proxy, "http://127.0.0.1:40000");
        assert_eq!(again.net.retries, 5);
        assert_eq!(again.net.cache_limit_mb, 512);
    }

    #[test]
    fn without_net_section_keeps_defaults() {
        let parsed = parse_config("{\"version\": 3, \"volume\": 300}").expect("конфиг разбирается");
        assert_eq!(parsed.net, NetConfig::default());
        assert_eq!(parsed.net.retries, 3);
        assert_eq!(parsed.net.connect_timeout_ms, 15_000);
        assert_eq!(parsed.net.receive_timeout_ms, 30_000);
        assert_eq!(parsed.net.cache_limit_mb, 0);
    }

    #[test]
    fn migrates_to_queue_version() {
        // Конфиг версии 4 не содержит очереди: после миграции очередь пустая.
        let old = "{\"version\": 4, \"volume\": 400, \"net\": {\"proxy\": \"\"}}";
        let mut config = parse_config(old).expect("конфиг разбирается");
        assert_eq!(config.version, CONFIG_VERSION);
        assert!(config.queue.is_empty());
        assert_eq!(config.net.proxy, "");

        config
            .queue
            .add(local_queue_item("saved.mp3", "Saved", "Someone"));
        config.queue.select(Some(0));
        let written = write_config(&config);
        assert!(written.contains("\"queue\""));
        assert!(written.contains("\"version\": 7"));

        let again = parse_config(&written).expect("записанный конфиг разбирается");
        assert_eq!(again.queue.len(), 1);
        assert_eq!(
            again.queue.current().map(|item| item.id.as_str()),
            Some("saved.mp3")
        );
        assert_eq!(again.queue.selected(), Some(0));
    }

    #[test]
    fn reads_and_writes_lrclib_settings() {
        // Конфиг версии 6 без lrclib: включён по умолчанию, миграция 6 -> 7.
        let mut config = parse_config("{\"version\": 6}").expect("конфиг разбирается");
        assert_eq!(config.version, CONFIG_VERSION);
        assert!(config.lrclib.enabled);

        config.lrclib.enabled = false;
        let text = write_config(&config);
        assert!(text.contains("\"lrclib\""));

        let again = parse_config(&text).expect("записанный конфиг разбирается");
        assert!(!again.lrclib.enabled);
    }

    #[test]
    fn resume_position_skips_the_tail() {
        assert_eq!(resume_position(0, 200_000, RESUME_TAIL_MS), 0);
        assert_eq!(resume_position(120_000, 200_000, RESUME_TAIL_MS), 120_000);
        // У самого конца — с начала.
        assert_eq!(resume_position(198_000, 200_000, RESUME_TAIL_MS), 0);
        // Длительность неизвестна — позиция остаётся.
        assert_eq!(resume_position(120_000, 0, RESUME_TAIL_MS), 120_000);
        assert_eq!(resume_position(-5, 1000, RESUME_TAIL_MS), 0);
    }

    #[test]
    fn written_config_is_stable_after_reading() {
        let written = write_config(&Config::default());
        let parsed = parse_config(&written).expect("конфиг разбирается");
        assert_eq!(write_config(&parsed), written);
    }
}
