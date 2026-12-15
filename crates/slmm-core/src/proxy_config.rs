//! Разбор строки прокси из настроек и командной строки.
//!
//! Чистая логика без сети: тот же разбор используют транспорт, диагностика и
//! тесты. Поддерживаются `http://host[:port]`, `https://…` и `socks5://…`;
//! пустая строка — прямое соединение.
//!
//! Порт `src/core/proxy_config.h`.

use std::fmt;

use thiserror::Error;

/// Как соединяться с сетью.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProxyMode {
    /// Без прокси.
    #[default]
    Direct,
    /// HTTP/HTTPS-прокси, в том числе WARP Local proxy.
    Http,
    Socks5,
}

impl ProxyMode {
    /// Короткое имя для диагностики.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Direct => "прямо",
            Self::Http => "http",
            Self::Socks5 => "socks5",
        }
    }

    /// Порт по умолчанию для схемы; у прямого соединения его нет.
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Socks5 => 1080,
            Self::Direct => 0,
        }
    }
}

/// Разобранный адрес прокси. Существует только для корректной строки: ошибка
/// разбора — это `ProxyError`, а не «объект с признаком invalid».
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxySpec {
    pub mode: ProxyMode,
    pub host: String,
    pub port: u16,
}

/// Почему строка прокси не разобрана. Текст совпадает с C++-версией: его
/// показывают в диагностике сети.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ProxyError {
    #[error("нет схемы: нужен http:// или socks5://")]
    NoScheme,
    #[error("неизвестная схема: {0}")]
    UnknownScheme(String),
    #[error("не указан адрес прокси")]
    MissingHost,
    #[error("прокси с авторизацией не поддерживаются")]
    Authentication,
    #[error("не закрыта скобка в IPv6-адресе")]
    Ipv6Unclosed,
    #[error("после IPv6-адреса нужен порт через ':'")]
    Ipv6Port,
    #[error("неверный порт прокси")]
    BadPort,
    #[error("порт прокси вне диапазона")]
    PortRange,
}

/// Разбирает строку прокси. Пустая строка (и одни пробелы) — прямое соединение.
pub fn parse_proxy(text: &str) -> Result<ProxySpec, ProxyError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(ProxySpec {
            mode: ProxyMode::Direct,
            host: String::new(),
            port: 0,
        });
    }

    let Some(mark) = text.find("://") else {
        return Err(ProxyError::NoScheme);
    };
    let scheme = text[..mark].to_ascii_lowercase();
    let mode = match scheme.as_str() {
        "http" | "https" => ProxyMode::Http,
        "socks5" | "socks5h" => ProxyMode::Socks5,
        _ => return Err(ProxyError::UnknownScheme(scheme)),
    };

    let rest = &text[mark + 3..];
    let authority = match rest.find(['/', '?', '#']) {
        Some(cut) => &rest[..cut],
        None => rest,
    };
    if authority.is_empty() {
        return Err(ProxyError::MissingHost);
    }
    if authority.contains('@') {
        return Err(ProxyError::Authentication);
    }

    let (host, port_text) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(close) = bracketed.find(']') else {
            return Err(ProxyError::Ipv6Unclosed);
        };
        let host = &bracketed[..close];
        let after = &bracketed[close + 1..];
        let port_text = if after.is_empty() {
            ""
        } else {
            match after.strip_prefix(':') {
                Some(port) => port,
                None => return Err(ProxyError::Ipv6Port),
            }
        };
        (host, port_text)
    } else {
        match authority.rfind(':') {
            Some(colon) => (&authority[..colon], &authority[colon + 1..]),
            None => (authority, ""),
        }
    };
    if host.is_empty() {
        return Err(ProxyError::MissingHost);
    }

    let port = if port_text.is_empty() {
        mode.default_port()
    } else {
        parse_port(port_text)?
    };

    Ok(ProxySpec {
        mode,
        host: host.to_owned(),
        port,
    })
}

fn parse_port(text: &str) -> Result<u16, ProxyError> {
    let mut value: u32 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return Err(ProxyError::BadPort);
        }
        value = value * 10 + u32::from(byte - b'0');
        if value > 65_535 {
            return Err(ProxyError::PortRange);
        }
    }
    if value == 0 {
        return Err(ProxyError::PortRange);
    }
    // Проверено выше: значение в 1..=65535.
    u16::try_from(value).map_err(|_| ProxyError::PortRange)
}

/// Адрес в виде `host:port`, понятном транспорту и человеку. У прямого
/// соединения адреса нет; IPv6 берётся в скобки.
pub fn proxy_endpoint(spec: &ProxySpec) -> String {
    if spec.mode == ProxyMode::Direct {
        return String::new();
    }
    let host = if spec.host.contains(':') {
        format!("[{}]", spec.host)
    } else {
        spec.host.clone()
    };
    format!("{host}:{}", spec.port)
}

/// Читаемое название для сообщений: «HTTP-прокси 127.0.0.1:40000».
pub fn proxy_label(spec: &ProxySpec) -> String {
    if spec.mode == ProxyMode::Direct {
        return "прямое соединение".to_owned();
    }
    let name = if spec.mode == ProxyMode::Http {
        "HTTP-прокси"
    } else {
        "SOCKS5-прокси"
    };
    format!("{name} {}", proxy_endpoint(spec))
}

/// Порт пресета WARP Local proxy.
pub const WARP_PROXY_PORT: u16 = 40_000;

/// Адрес WARP Local proxy: одна кнопка подставляет готовую строку, порт правится.
pub fn warp_local_proxy(port: u16) -> String {
    format!("http://127.0.0.1:{}", port.clamp(1, 65_535))
}

/// Проверяет, идёт ли хост мимо прокси: `127.0.0.1;localhost;192.168.*`.
/// `<local>` означает имена без точки. Список разделяется `;`, `,` или пробелом.
pub fn proxy_bypass_matches(host: &str, bypass: &str) -> bool {
    let lower_host = host.to_ascii_lowercase();
    for entry in bypass.split([';', ',', ' ']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry == "<local>" && !lower_host.contains('.') {
            return true;
        }
        if wildcard_match(&lower_host, &entry.to_ascii_lowercase()) {
            return true;
        }
    }
    false
}

/// Совпадение с шаблоном, где `?` — один символ, а `*` — любая строка.
fn wildcard_match(value: &str, pattern: &str) -> bool {
    let value: Vec<char> = value.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut value_at, mut pattern_at) = (0, 0);
    let mut star: Option<usize> = None;
    let mut retry = 0;

    while value_at < value.len() {
        if pattern_at < pattern.len()
            && (pattern[pattern_at] == '?' || pattern[pattern_at] == value[value_at])
        {
            value_at += 1;
            pattern_at += 1;
        } else if pattern_at < pattern.len() && pattern[pattern_at] == '*' {
            star = Some(pattern_at);
            pattern_at += 1;
            retry = value_at;
        } else if let Some(star_at) = star {
            pattern_at = star_at + 1;
            retry += 1;
            value_at = retry;
        } else {
            return false;
        }
    }
    while pattern_at < pattern.len() && pattern[pattern_at] == '*' {
        pattern_at += 1;
    }
    pattern_at == pattern.len()
}

impl fmt::Display for ProxySpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&proxy_label(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_direct_http_and_socks5() {
        let spec = parse_proxy("").expect("пустая строка — прямое соединение");
        assert_eq!(spec.mode, ProxyMode::Direct);
        assert_eq!(ProxyMode::Direct.name(), "прямо");
        assert!(proxy_endpoint(&spec).is_empty());
        assert_eq!(proxy_label(&spec), "прямое соединение");

        let spec = parse_proxy("http://127.0.0.1:40000").expect("HTTP-прокси разбирается");
        assert_eq!(spec.mode, ProxyMode::Http);
        assert_eq!(spec.host, "127.0.0.1");
        assert_eq!(spec.port, 40_000);
        assert_eq!(proxy_endpoint(&spec), "127.0.0.1:40000");
        assert_eq!(proxy_label(&spec), "HTTP-прокси 127.0.0.1:40000");

        let spec = parse_proxy("socks5://proxy.example:1080").expect("SOCKS5 разбирается");
        assert_eq!(spec.mode, ProxyMode::Socks5);
        assert_eq!(proxy_endpoint(&spec), "proxy.example:1080");
    }

    #[test]
    fn fills_default_ports_and_rejects_garbage() {
        let spec = parse_proxy("http://proxy.test").expect("порт по умолчанию");
        assert_eq!(spec.port, 80);
        let spec = parse_proxy("socks5://proxy.test/").expect("хвост пути отбрасывается");
        assert_eq!(spec.port, 1080);
        let spec = parse_proxy("https://[::1]").expect("IPv6 в скобках");
        assert_eq!(proxy_endpoint(&spec), "[::1]:80");

        assert_eq!(parse_proxy("127.0.0.1:40000"), Err(ProxyError::NoScheme));
        assert_eq!(
            parse_proxy("ftp://proxy.test:21"),
            Err(ProxyError::UnknownScheme("ftp".to_owned()))
        );
        assert_eq!(
            parse_proxy("http://user:pass@proxy.test:8080"),
            Err(ProxyError::Authentication)
        );
        assert_eq!(
            parse_proxy("http://proxy.test:70000"),
            Err(ProxyError::PortRange)
        );
        assert_eq!(
            parse_proxy("http://proxy.test:port"),
            Err(ProxyError::BadPort)
        );
        assert_eq!(parse_proxy("http://"), Err(ProxyError::MissingHost));
        assert_eq!(parse_proxy("http://[::1"), Err(ProxyError::Ipv6Unclosed));
    }

    #[test]
    fn warp_preset_uses_local_proxy_port() {
        assert_eq!(warp_local_proxy(WARP_PROXY_PORT), "http://127.0.0.1:40000");
        assert_eq!(warp_local_proxy(50_000), "http://127.0.0.1:50000");
        assert_eq!(warp_local_proxy(0), "http://127.0.0.1:1");

        let spec = parse_proxy(&warp_local_proxy(40_001)).expect("пресет разбирается");
        assert_eq!(spec.mode, ProxyMode::Http);
        assert_eq!(spec.port, 40_001);
    }

    #[test]
    fn bypass_matches_hosts_and_wildcards() {
        let bypass = "127.0.0.1;localhost;192.168.*;<local>";
        assert!(proxy_bypass_matches("127.0.0.1", bypass));
        assert!(proxy_bypass_matches("LOCALHOST", bypass));
        assert!(proxy_bypass_matches("192.168.1.50", bypass));
        assert!(proxy_bypass_matches("printer", bypass));
        assert!(!proxy_bypass_matches("api.deezer.com", bypass));

        // Пустой список ничего не исключает.
        assert!(!proxy_bypass_matches("localhost", ""));
        // Шаблон с `?` и запятыми.
        assert!(proxy_bypass_matches("host1", "other,ho?t?"));
    }
}
