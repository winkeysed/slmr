//! Разбор аргументов командной строки. Функция не знает про `argv`: получает
//! список строк, поэтому поведение проверяется юнит-тестами без запуска
//! процесса.
//!
//! Порт `src/core/options.h`. Порядок аргументов важен: `--warp-port` после
//! `--warp-proxy` меняет уже подставленный адрес, а `--proxy` отменяет пресет.

use thiserror::Error;

use crate::proxy_config::{WARP_PROXY_PORT, warp_local_proxy};

/// Всё, что можно задать на один запуск. Значения по умолчанию берутся из
/// настроек или из констант, поэтому структура создаётся только разбором.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub audio: String,
    pub art: String,
    pub lyrics: String,
    pub config: String,
    /// Тема оформления на этот запуск.
    pub theme: String,
    pub demo: bool,
    pub help: bool,
    /// Показать список встроенных тем и выйти.
    pub themes: bool,
    /// Начать с начала, сохранённую позицию не применять.
    pub fresh: bool,
    /// Не записывать состояние в настройки.
    pub no_save: bool,
    /// Проверить сеть и выйти.
    pub net_check: bool,
    /// Прокси задан в командной строке.
    pub proxy_set: bool,
    /// Подставлен пресет WARP Local proxy.
    pub warp_proxy: bool,
    pub warp_port: u16,
    /// Адрес прокси, если задан вручную; пусто — прямое соединение.
    pub proxy: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            audio: String::new(),
            art: String::new(),
            lyrics: String::new(),
            config: String::new(),
            theme: String::new(),
            demo: false,
            help: false,
            themes: false,
            fresh: false,
            no_save: false,
            net_check: false,
            proxy_set: false,
            warp_proxy: false,
            warp_port: WARP_PROXY_PORT,
            proxy: String::new(),
        }
    }
}

/// Почему аргументы не разобраны. Сообщения показываются пользователю как есть.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum OptionsError {
    #[error("После --warp-port нужен номер порта")]
    MissingWarpPort,
    #[error("Неверный порт: {0}")]
    BadWarpPort(String),
    #[error("После --proxy нужен адрес (или пустая строка для прямого соединения)")]
    MissingProxy,
    #[error("После {0} нужен путь к файлу")]
    MissingPath(String),
    #[error("Неизвестный аргумент: {0}")]
    Unknown(String),
    #[error("Указано несколько аудиофайлов")]
    SeveralAudioFiles,
}

/// Разбирает аргументы. Пустой список — все значения по умолчанию.
pub fn parse_options<I, S>(args: I) -> Result<Options, OptionsError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args
        .into_iter()
        .map(|argument| argument.as_ref().to_owned())
        .collect();
    let mut options = Options::default();
    let mut index = 0;

    while index < args.len() {
        let argument = args[index].as_str();
        match argument {
            "--demo" => options.demo = true,
            "--themes" => options.themes = true,
            "--fresh" => options.fresh = true,
            "--no-save" => options.no_save = true,
            "--help" | "-h" => options.help = true,
            "--net-check" => options.net_check = true,
            "--warp-proxy" => {
                // Одна кнопка: подставить готовый адрес WARP Local proxy.
                options.warp_proxy = true;
                options.proxy = warp_local_proxy(options.warp_port);
                options.proxy_set = true;
            }
            "--warp-port" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(OptionsError::MissingWarpPort);
                };
                options.warp_port = parse_warp_port(value)?;
                if options.warp_proxy {
                    options.proxy = warp_local_proxy(options.warp_port);
                    options.proxy_set = true;
                }
                index += 1;
            }
            "--proxy" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(OptionsError::MissingProxy);
                };
                options.proxy.clone_from(value);
                options.proxy_set = true;
                options.warp_proxy = false;
                index += 1;
            }
            "--art" | "--lyrics" | "--config" | "--theme" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(OptionsError::MissingPath(argument.to_owned()));
                };
                let slot = match argument {
                    "--art" => &mut options.art,
                    "--lyrics" => &mut options.lyrics,
                    "--theme" => &mut options.theme,
                    _ => &mut options.config,
                };
                slot.clone_from(value);
                index += 1;
            }
            _ => {
                // Форма с '=' позволяет задать пустую строку даже там, где
                // командная оболочка съедает пустой аргумент.
                if let Some(value) = argument.strip_prefix("--proxy=") {
                    options.proxy = value.to_owned();
                    options.proxy_set = true;
                    options.warp_proxy = false;
                } else if argument.starts_with('-') {
                    return Err(OptionsError::Unknown(argument.to_owned()));
                } else if options.audio.is_empty() {
                    options.audio = argument.to_owned();
                } else {
                    return Err(OptionsError::SeveralAudioFiles);
                }
            }
        }
        index += 1;
    }
    Ok(options)
}

/// Порт из аргумента: только цифры, 1–65535.
fn parse_warp_port(value: &str) -> Result<u16, OptionsError> {
    let mut port: u32 = 0;
    for byte in value.bytes() {
        if !byte.is_ascii_digit() {
            return Err(OptionsError::BadWarpPort(value.to_owned()));
        }
        port = port * 10 + u32::from(byte - b'0');
        if port > 65_535 {
            return Err(OptionsError::BadWarpPort(value.to_owned()));
        }
    }
    if port == 0 {
        return Err(OptionsError::BadWarpPort(value.to_owned()));
    }
    u16::try_from(port).map_err(|_| OptionsError::BadWarpPort(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_command_line() {
        let options = parse_options(["track.mp3", "--art", "cover.txt", "--lyrics", "song.lrc"])
            .expect("аргументы разбираются");
        assert_eq!(options.audio, "track.mp3");
        assert_eq!(options.art, "cover.txt");
        assert_eq!(options.lyrics, "song.lrc");
        assert!(!options.demo);
        assert!(!options.help);
    }

    #[test]
    fn parses_flags() {
        let demo = parse_options(["--demo"]).expect("флаг разбирается");
        assert!(demo.demo);

        let help = parse_options(["-h"]).expect("короткий флаг разбирается");
        assert!(help.help);

        let themes = parse_options(["--themes"]).expect("список тем разбирается");
        assert!(themes.themes);
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            parse_options(["--art"]),
            Err(OptionsError::MissingPath("--art".to_owned()))
        );
        assert_eq!(
            parse_options(["--nope"]),
            Err(OptionsError::Unknown("--nope".to_owned()))
        );
        assert_eq!(
            parse_options(["a.mp3", "b.mp3"]),
            Err(OptionsError::SeveralAudioFiles)
        );
    }

    #[test]
    fn parses_settings_flags() {
        let options = parse_options(["track.mp3", "--fresh", "--no-save", "--config", "my.json"])
            .expect("аргументы разбираются");
        assert!(options.fresh);
        assert!(options.no_save);
        assert_eq!(options.config, "my.json");
        assert_eq!(options.audio, "track.mp3");

        assert_eq!(
            parse_options(["--config"]),
            Err(OptionsError::MissingPath("--config".to_owned()))
        );
    }

    #[test]
    fn sets_proxy_preset_and_net_check() {
        let options = parse_options(["--net-check", "--warp-proxy", "--warp-port", "41000"])
            .expect("аргументы разбираются");
        assert!(options.net_check);
        assert!(options.warp_proxy);
        assert!(options.proxy_set);
        assert_eq!(options.proxy, "http://127.0.0.1:41000");

        // Порт до пресета тоже учитывается.
        let options =
            parse_options(["--warp-port", "42000", "--warp-proxy"]).expect("порядок не важен");
        assert_eq!(options.proxy, "http://127.0.0.1:42000");

        let options =
            parse_options(["--proxy", "socks5://proxy.test:1080"]).expect("прокси разбирается");
        assert!(options.proxy_set);
        assert_eq!(options.proxy, "socks5://proxy.test:1080");
        assert!(!options.warp_proxy);

        for empty in [
            parse_options(["--proxy", ""]).expect("пустой прокси"),
            parse_options(["--proxy="]).expect("пустой прокси через '='"),
        ] {
            assert!(empty.proxy_set);
            assert!(empty.proxy.is_empty());
        }

        assert_eq!(
            parse_options(["--warp-port", "70000"]),
            Err(OptionsError::BadWarpPort("70000".to_owned()))
        );
        assert_eq!(
            parse_options(["--warp-port", "0"]),
            Err(OptionsError::BadWarpPort("0".to_owned()))
        );
        assert_eq!(
            parse_options(["--warp-port", "12a"]),
            Err(OptionsError::BadWarpPort("12a".to_owned()))
        );
        assert_eq!(
            parse_options(["--warp-port"]),
            Err(OptionsError::MissingWarpPort)
        );
    }

    #[test]
    fn manual_proxy_cancels_the_preset() {
        let options = parse_options(["--warp-proxy", "--proxy=http://10.0.0.1:8080"])
            .expect("аргументы разбираются");
        assert!(!options.warp_proxy);
        assert_eq!(options.proxy, "http://10.0.0.1:8080");
    }
}
