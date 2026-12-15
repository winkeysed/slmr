//! `slmm-app` — единственное место, где соединяются ядро, сеть, источники,
//! звук и интерфейс: аргументы командной строки, главный цикл, сохранение.
//!
//! Порт `app/main.cpp`, `app/source_worker.*` и `app/net_check.*` (шаг 9,
//! `reRust.md` §7). Здесь — запуск: пути, настройки, справка, `--net-check`.
//! Цикл и состояние — в [`runtime`].

#![forbid(unsafe_code)]

mod files;
mod items;
mod log;
mod lyrics_store;
mod net_check;
mod runtime;
mod worker;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use slmm_core::{
    CONFIG_VERSION, Config, Options, THEME_COUNT, parse_config, parse_options, theme_name,
    write_config,
};

use crate::files::{
    app_data_dir, executable_dir, file_exists, path_text, read_text, resolve_configured,
    write_file_atomic,
};
use crate::log::Logger;
use crate::net_check::{format_net_check, run_net_check};
use crate::runtime::{App, Paths, Start};

const REPOSITORY: &str = "https://github.com/winkeysed/SLMM";

fn print_usage(paths: &Paths, config: &Path) {
    println!(
        "\
slmr {version} — терминальный аудиоплеер с синхронным текстом

Файлы:
  программа   {base}
  музыка      {music}  (.mp3, .wav, .flac, .ogg, по имени файла)
  тексты      {synced}{sep}<имя трека>.lrc или LRC рядом с треком
  арт         {art}
  настройки   {config}
  кэш         {cache}

Использование:
  slmr                          папка музыки или очередь из настроек
  slmr ТРЕК [--lyrics ФАЙЛ]      один файл, текст можно задать явно
  slmr --demo                   интерфейс без звука
  slmr --net-check              проверить сеть и прокси и выйти

Параметры:
  --art ФАЙЛ       ASCII-арт
  --lyrics ФАЙЛ    текст вместо поиска по имени трека
  --config ФАЙЛ    другой файл настроек
  --theme ИМЯ      тема (список: --themes)
  --fresh          начать трек с начала
  --no-save        не записывать настройки
  --proxy АДРЕС    http://, socks5:// или пусто (--proxy=) — напрямую
  --warp-proxy     локальный прокси Cloudflare WARP, --warp-port ПОРТ для другого порта
  -h, --help       эта справка;  -V, --version  версия

Управление: H в плеере показывает все клавиши.
Исходники: {REPOSITORY}",
        version = env!("CARGO_PKG_VERSION"),
        base = path_text(&paths.base),
        music = path_text(&paths.music),
        synced = path_text(&paths.synced),
        art = path_text(&paths.art),
        config = path_text(config),
        cache = path_text(&paths.cache_root),
        sep = std::path::MAIN_SEPARATOR,
    );
}

fn print_themes() {
    println!("Темы:");
    for index in 0..THEME_COUNT {
        println!("  {}", theme_name(index));
    }
}

/// Чем закончилось чтение настроек. Битый или более новый файл не
/// перезаписывается: ручная правка пользователя или новая версия дороже записи.
struct LoadedConfig {
    config: Config,
    writable: bool,
    /// Настройки прочитаны из старого места (`%APPDATA%\SlMM`) и ещё не перенесены.
    legacy: bool,
}

fn load_config(config_path: &Path, legacy_path: Option<&Path>, logger: &Logger) -> LoadedConfig {
    let (source, legacy) = if file_exists(config_path) {
        (Some(config_path), false)
    } else if let Some(legacy) = legacy_path.filter(|path| file_exists(path)) {
        (Some(legacy), true)
    } else {
        (None, false)
    };
    let Some(source) = source else {
        return LoadedConfig {
            config: Config::default(),
            writable: true,
            legacy: false,
        };
    };

    let parsed = read_text(source)
        .ok_or_else(|| "файл не читается".to_owned())
        .and_then(|text| parse_config(&text).map_err(|error| error.to_string()));
    match parsed {
        Ok(config) => {
            let newer = config.version > CONFIG_VERSION;
            if newer {
                logger.warning(&format!(
                    "настройки от более новой версии ({}), запись выключена: {}",
                    config.version,
                    path_text(source)
                ));
            } else {
                logger.info(&format!("настройки прочитаны: {}", path_text(source)));
            }
            LoadedConfig {
                config,
                writable: !newer,
                legacy,
            }
        }
        Err(error) => {
            logger.warning(&format!(
                "настройки не прочитаны, запись выключена ({error}): {}",
                path_text(source)
            ));
            LoadedConfig {
                config: Config::default(),
                writable: false,
                legacy: false,
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    if args
        .iter()
        .any(|argument| argument == "-V" || argument == "--version")
    {
        println!("slmr {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let options = match parse_options(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("Ошибка: {error}\nСправка: slmr --help");
            return ExitCode::from(2);
        }
    };
    run(options)
}

fn run(options: Options) -> ExitCode {
    let base = executable_dir();
    let assets = base.join("assets");
    let data_dir = app_data_dir();

    // Настройки лежат рядом с программой. Старый файл из профиля читается один раз
    // и переносится: две копии быстро расходятся.
    let config_path = if options.config.is_empty() {
        assets.join("config.json")
    } else {
        PathBuf::from(&options.config)
    };
    let legacy_path = if options.config.is_empty() {
        data_dir.as_ref().map(|dir| dir.join("config.json"))
    } else {
        None
    };
    let log_path = match &data_dir {
        Some(dir) if std::fs::create_dir_all(dir).is_ok() => dir.join("slmm.log"),
        _ => base.join("slmm.log"),
    };
    let default_cache = data_dir
        .as_ref()
        .map_or_else(|| base.join("cache"), |dir| dir.join("cache"));

    if options.help || options.themes {
        let paths = Paths {
            base: base.clone(),
            config: config_path.clone(),
            art: assets.join("ascii-art.txt"),
            music: assets.join("music"),
            synced: assets.join("synced"),
            configured_lyrics: None,
            cache_root: default_cache,
        };
        if options.help {
            print_usage(&paths, &config_path);
        } else {
            print_themes();
        }
        return ExitCode::SUCCESS;
    }

    let logger = Logger::open(&log_path);
    logger.info(&format!("запуск slmr {}", env!("CARGO_PKG_VERSION")));

    let loaded = load_config(&config_path, legacy_path.as_deref(), &logger);
    let mut config = loaded.config;
    let save_enabled = !options.no_save && loaded.writable;
    if loaded.legacy && save_enabled {
        match write_file_atomic(&config_path, &write_config(&config)) {
            Ok(()) => logger.info(&format!(
                "настройки перенесены рядом с программой: {}",
                path_text(&config_path)
            )),
            Err(error) => logger.warning(&format!("настройки не перенесены: {error}")),
        }
    }

    // Прокси из командной строки запоминается: второй запуск идёт тем же путём.
    if options.proxy_set {
        config.net.proxy.clone_from(&options.proxy);
        if save_enabled {
            if let Err(error) = write_file_atomic(&config_path, &write_config(&config)) {
                logger.warning(&format!("прокси не сохранён: {error}"));
            }
        }
    }

    if options.net_check {
        return match run_net_check(&config.net) {
            Ok(result) => {
                print!("{}", format_net_check(&result));
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Проверка сети не запустилась: {error}");
                ExitCode::from(2)
            }
        };
    }

    let art = if options.art.is_empty() {
        resolve_configured(&base, &config.art).unwrap_or_else(|| assets.join("ascii-art.txt"))
    } else {
        PathBuf::from(&options.art)
    };
    let configured_lyrics = if options.lyrics.is_empty() {
        resolve_configured(&base, &config.lyrics)
    } else {
        Some(PathBuf::from(&options.lyrics))
    };
    let paths = Paths {
        music: resolve_configured(&base, &config.music).unwrap_or_else(|| assets.join("music")),
        synced: assets.join("synced"),
        cache_root: resolve_configured(&base, &config.net.cache_dir).unwrap_or(default_cache),
        config: config_path.clone(),
        base,
        art,
        configured_lyrics,
    };

    let mut app = match App::start(options, paths.clone(), config, save_enabled, logger) {
        Start::Ready(app) => app,
        Start::Failed(error) => {
            eprintln!("Ошибка: {error}\nПроверьте файл или запустите slmr --demo.");
            return ExitCode::from(1);
        }
    };

    // Паника в цикле не должна оставить терминал в сыром режиме.
    slmm_ui::install_panic_hook();
    match app.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Ошибка: {error}");
            ExitCode::from(1)
        }
    }
}
