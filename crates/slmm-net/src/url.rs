//! Разбор URL, percent-encoding и склейка query. Чистая логика: ни сети, ни
//! `windows.h`. Нужна сетевому слою и разбору ссылок на платформы.
//!
//! Порт `src/net/url.cpp`. Своя разборка вместо `url`-крейта: схемы без
//! авторитета (`spotify:track:ID`) должны переживать разбор и обратную сборку.

/// Разобранный адрес. У обычных адресов (`http`, `https`) заполнены host, port
/// и path; у схем без авторитета (`spotify:track:ID`) — scheme, path и opaque.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Url {
    /// Без двоеточия, в нижнем регистре.
    pub scheme: String,
    /// Логин:пароль, если были.
    pub user_info: String,
    /// Без порта и без квадратных скобок IPv6.
    pub host: String,
    /// 0 — порт по умолчанию для схемы.
    pub port: u16,
    /// С ведущим `/` либо без него у opaque-форм.
    pub path: String,
    /// Без `?`.
    pub query: String,
    /// Без `#`.
    pub fragment: String,
    /// `true` для `spotify:track:ID` и подобных.
    pub opaque: bool,
}

/// Порт по умолчанию для схемы. 0 — схема неизвестна.
pub fn default_port_for_scheme(scheme: &str) -> u16 {
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        "socks5" | "socks5h" => 1080,
        _ => 0,
    }
}

/// Разбирает адрес. `None` — нет схемы или адрес битый.
pub fn parse_url(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    let colon = text.find(':')?;
    if colon == 0 {
        return None;
    }
    for (index, byte) in text[..colon].bytes().enumerate() {
        let alpha = byte.is_ascii_alphabetic();
        let digit = byte.is_ascii_digit();
        let sign = matches!(byte, b'+' | b'-' | b'.');
        if !alpha && !(digit && index > 0) && !sign {
            return None;
        }
    }

    let mut url = Url {
        scheme: text[..colon].to_ascii_lowercase(),
        ..Url::default()
    };
    let rest = &text[colon + 1..];

    if let Some(authority_and_tail) = rest.strip_prefix("//") {
        let cut = authority_and_tail.find(['/', '?', '#']);
        let (authority, tail) = match cut {
            Some(cut) => (&authority_and_tail[..cut], &authority_and_tail[cut..]),
            None => (authority_and_tail, ""),
        };
        parse_host_port(authority, &mut url)?;

        let (before_fragment, fragment) = split_at_mark(tail, '#');
        let (path, query) = split_at_mark(before_fragment, '?');
        url.fragment = fragment.to_owned();
        url.query = query.to_owned();
        url.path = if path.is_empty() {
            "/".to_owned()
        } else {
            path.to_owned()
        };
    } else {
        // Схема без авторитета: spotify:track:ID, mailto:…
        url.opaque = true;
        let (before_fragment, fragment) = split_at_mark(rest, '#');
        let (path, query) = split_at_mark(before_fragment, '?');
        url.fragment = fragment.to_owned();
        url.query = query.to_owned();
        url.path = path.to_owned();
    }

    Some(url)
}

/// Делит строку по первому вхождению знака. Хвост — без самого знака; если
/// знака нет, хвост пустой.
fn split_at_mark(text: &str, mark: char) -> (&str, &str) {
    match text.find(mark) {
        Some(position) => (&text[..position], &text[position + mark.len_utf8()..]),
        None => (text, ""),
    }
}

/// Хост и порт из authority. `None`, если порт не число или хост пустой.
fn parse_host_port(authority: &str, url: &mut Url) -> Option<()> {
    let (user_info, host_port) = match authority.rfind('@') {
        Some(at) => (&authority[..at], &authority[at + 1..]),
        None => ("", authority),
    };
    url.user_info = user_info.to_owned();

    let (host, port_text) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let close = bracketed.find(']')?;
        let host = &bracketed[..close];
        let rest = &bracketed[close + 1..];
        if rest.is_empty() {
            (host, "")
        } else {
            (host, rest.strip_prefix(':')?)
        }
    } else {
        match host_port.rfind(':') {
            Some(colon) => (&host_port[..colon], &host_port[colon + 1..]),
            None => (host_port, ""),
        }
    };
    if host.is_empty() {
        return None;
    }
    url.host = host.to_ascii_lowercase();

    if !port_text.is_empty() {
        if port_text.len() > 5 {
            return None;
        }
        let mut value: u32 = 0;
        for byte in port_text.bytes() {
            if !byte.is_ascii_digit() {
                return None;
            }
            value = value * 10 + u32::from(byte - b'0');
        }
        if value == 0 || value > 65_535 {
            return None;
        }
        url.port = u16::try_from(value).ok()?;
    }
    Some(())
}

/// Собирает адрес обратно из разобранного.
pub fn build_url(url: &Url) -> String {
    let mut out = String::new();
    out.push_str(&url.scheme);
    out.push(':');
    if !url.opaque {
        out.push_str("//");
        if !url.user_info.is_empty() {
            out.push_str(&url.user_info);
            out.push('@');
        }
        if url.host.contains(':') {
            out.push('[');
            out.push_str(&url.host);
            out.push(']');
        } else {
            out.push_str(&url.host);
        }
        if url.port != 0 && url.port != default_port_for_scheme(&url.scheme) {
            out.push(':');
            out.push_str(&url.port.to_string());
        }
    }
    out.push_str(&url.path);
    if !url.query.is_empty() {
        out.push('?');
        out.push_str(&url.query);
    }
    if !url.fragment.is_empty() {
        out.push('#');
        out.push_str(&url.fragment);
    }
    out
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn is_sub_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'='
    )
}

fn encode_with(text: &str, allow_path_chars: bool) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        let path_char =
            allow_path_chars && (is_sub_delimiter(byte) || matches!(byte, b'/' | b':' | b'@'));
        if is_unreserved(byte) || path_char {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// Кодирование: unreserved-символы (`A-Z a-z 0-9 - . _ ~`) не трогаются,
/// остальные идут как `%XX` в верхнем регистре.
pub fn percent_encode(text: &str) -> String {
    encode_with(text, false)
}

/// То же, но для пути: сохраняются ещё `/`, `:` и `@`, а также подразделители.
pub fn percent_encode_path(text: &str) -> String {
    encode_with(text, true)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Раскодирование `%XX`. Недопустимые последовательности остаются как есть.
/// Байты, не образующие UTF-8, заменяются символом замены, а не роняют разбор.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Значение параметра запроса: пробел — `+`, остальное как в [`percent_encode`].
pub fn encode_form_value(text: &str) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if is_unreserved(byte) {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push(char::from(DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
        }
    }
    out
}

pub fn decode_form_value(text: &str) -> String {
    percent_decode(&text.replace('+', " "))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryParam {
    pub name: String,
    pub value: String,
}

impl QueryParam {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// Склейка query: `name=value&name2=value2`, имена и значения кодируются.
pub fn build_query(params: &[QueryParam]) -> String {
    let mut out = String::new();
    for param in params {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(&encode_form_value(&param.name));
        out.push('=');
        out.push_str(&encode_form_value(&param.value));
    }
    out
}

/// Разбор query: `a=1&b=2`; параметр без `=` — имя с пустым значением.
pub fn parse_query(query: &str) -> Vec<QueryParam> {
    let mut params = Vec::new();
    for piece in query.split('&') {
        if piece.is_empty() {
            continue;
        }
        let param = match piece.find('=') {
            Some(equals) => QueryParam {
                name: decode_form_value(&piece[..equals]),
                value: decode_form_value(&piece[equals + 1..]),
            },
            None => QueryParam {
                name: decode_form_value(piece),
                value: String::new(),
            },
        };
        params.push(param);
    }
    params
}

/// Значение первого параметра с таким именем.
pub fn query_value<'a>(params: &'a [QueryParam], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|param| param.name == name)
        .map(|param| param.value.as_str())
}

/// Хост для заголовка `Host`: порт по умолчанию не пишется.
pub fn host_for_header(url: &Url) -> String {
    let mut out = String::new();
    if url.host.contains(':') {
        out.push('[');
        out.push_str(&url.host);
        out.push(']');
    } else {
        out.push_str(&url.host);
    }
    if url.port != 0 && url.port != default_port_for_scheme(&url.scheme) {
        out.push(':');
        out.push_str(&url.port.to_string());
    }
    out
}

/// Разрешает адрес из заголовка `Location` относительно текущего.
pub fn resolve_redirect(base: &str, location: &str) -> String {
    let location = location.trim();
    if location.is_empty() {
        return base.to_owned();
    }
    reqwest::Url::parse(base)
        .and_then(|base_url| base_url.join(location))
        .map(|url| url.to_string())
        .unwrap_or_else(|_| location.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_address() {
        let url =
            parse_url("https://api.deezer.com/track/1234?x=1#frag").expect("адрес разбирается");
        assert_eq!(url.scheme, "https");
        assert_eq!(url.host, "api.deezer.com");
        assert_eq!(url.port, 0);
        assert_eq!(url.path, "/track/1234");
        assert_eq!(url.query, "x=1");
        assert_eq!(url.fragment, "frag");
        assert!(!url.opaque);
    }

    #[test]
    fn keeps_explicit_port_and_default_ports() {
        let url = parse_url("http://127.0.0.1:40000/proxy").expect("адрес разбирается");
        assert_eq!(url.host, "127.0.0.1");
        assert_eq!(url.port, 40_000);
        assert_eq!(url.path, "/proxy");
        assert_eq!(default_port_for_scheme("http"), 80);
        assert_eq!(default_port_for_scheme("HTTPS"), 443);
        assert_eq!(default_port_for_scheme("ftp"), 0);
    }

    #[test]
    fn parses_scheme_without_authority() {
        let url = parse_url("spotify:track:4uLU6hMCjMI75M1A2tKUQC").expect("адрес разбирается");
        assert!(url.opaque);
        assert_eq!(url.scheme, "spotify");
        assert_eq!(url.path, "track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(url.host, "");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_url("").is_none());
        assert!(parse_url("просто текст").is_none());
        assert!(parse_url("http://host:not-a-port/").is_none());
        assert!(parse_url("http://host:99999/").is_none());
        assert!(parse_url("http://").is_none());
    }

    #[test]
    fn percent_encoding_round_trips() {
        assert_eq!(
            percent_encode("привет"),
            "%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"
        );
        assert_eq!(
            percent_decode("%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"),
            "привет"
        );
        assert_eq!(percent_encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(percent_encode_path("/a b/c"), "/a%20b/c");
        assert_eq!(encode_form_value("a b"), "a+b");
        assert_eq!(decode_form_value("a%2Bb+c"), "a+b c");
        assert_eq!(
            decode_form_value(&encode_form_value("C++ и Rust")),
            "C++ и Rust"
        );
        // Битый процент не роняет разбор.
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn query_is_built_and_parsed() {
        let params = [
            QueryParam::new("q", "daft punk"),
            QueryParam::new("limit", "10"),
        ];
        let query = build_query(&params);
        assert_eq!(query, "q=daft+punk&limit=10");

        let parsed = parse_query(&query);
        assert_eq!(parsed.len(), 2);
        assert_eq!(query_value(&parsed, "q"), Some("daft punk"));
        assert_eq!(query_value(&parsed, "limit"), Some("10"));
        assert_eq!(query_value(&parsed, "missing"), None);

        // Параметр без '=' и пустые куски.
        let parsed = parse_query("a&b=&&c=3");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], QueryParam::new("a", ""));
        assert_eq!(parsed[2], QueryParam::new("c", "3"));
    }

    #[test]
    fn redirect_is_resolved_against_base() {
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "https://b.test/z"),
            "https://b.test/z"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "/z"),
            "https://a.test/z"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "z"),
            "https://a.test/x/z"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "//c.test/z"),
            "https://c.test/z"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "  "),
            "https://a.test/x/y"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y?old=1", "?new=2"),
            "https://a.test/x/y?new=2"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y", "../z"),
            "https://a.test/z"
        );
        assert_eq!(
            resolve_redirect("https://a.test/x/y?old=1", "#part"),
            "https://a.test/x/y?old=1#part"
        );
    }

    #[test]
    fn url_is_rebuilt_as_it_was() {
        let url = parse_url("https://a.test:8443/p?x=1").expect("адрес разбирается");
        assert_eq!(build_url(&url), "https://a.test:8443/p?x=1");
        assert_eq!(host_for_header(&url), "a.test:8443");

        // Порт по умолчанию в сборку не попадает, IPv6 — в скобках.
        let url = parse_url("https://a.test:443/p").expect("адрес разбирается");
        assert_eq!(build_url(&url), "https://a.test/p");
        let url = parse_url("http://[::1]:8080/x").expect("адрес разбирается");
        assert_eq!(host_for_header(&url), "[::1]:8080");
    }
}
