//! Настоящая сеть поверх `reqwest`. Единственное место в `slmm-net`, которое
//! знает про сокеты и TLS: [`HttpClient`](crate::http::HttpClient) остаётся
//! политикой и проверяется на подставном транспорте.
//!
//! Порт `src/platform/win_net.*` и `src/platform/net_transport.*`. В C++ было
//! два backend'а (WinHTTP и OpenSSL) с переключением при поломке системного TLS;
//! `rustls` одинаков на всех платформах, поэтому запасной путь не нужен.
//!
//! Прокси разбирается ядром ([`parse_proxy`]), а здесь только превращается в
//! `reqwest::Proxy`. Обход прокси — тоже правило ядра
//! ([`proxy_bypass_matches`]), чтобы настройка вела себя одинаково с C++.
//!
//! Снаружи транспорт блокирующий: `reqwest` асинхронный, поэтому внутри живёт
//! однопоточный `tokio`-рантайм. Чтение тела обёрнуто в таймаут на кусок —
//! ровно то, что WinHTTP делал через receive timeout. Общий лимит времени
//! запроса остаётся политикой [`HttpClient`](crate::http::HttpClient).

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use slmm_core::proxy_config::{ProxyMode, parse_proxy, proxy_bypass_matches};

use crate::http::{
    HttpErrorKind, HttpHeader, HttpMethod, HttpRequest, Transport, TransportError, header_value,
};
use crate::url::parse_url;

/// Таймауты и агент по умолчанию. `read` — на одно чтение тела, а не на весь
/// файл: иначе большой трек обрывался бы по общему лимиту.
#[derive(Clone, Debug)]
pub struct TransportSettings {
    pub connect_timeout: Duration,
    /// 0 — без таймаута на чтение.
    pub read_timeout: Duration,
    pub user_agent: String,
}

impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_millis(15_000),
            read_timeout: Duration::from_millis(30_000),
            user_agent: "SLMM/1.0".to_owned(),
        }
    }
}

/// `reqwest`-транспорт. Клиент строится заранее и переиспользуется: соединения
/// и TLS-сессии живут внутри него, как пул WinHTTP.
pub struct ReqwestTransport {
    runtime: tokio::runtime::Runtime,
    settings: TransportSettings,
    /// Без прокси. Обычно это ещё и обходной путь для адресов из bypass.
    direct: reqwest::Client,
    /// Клиент с прокси; `None` — прямое соединение.
    proxied: Option<reqwest::Client>,
    /// Адрес прокси для журнала; `None` — прямо.
    proxy: Option<String>,
    bypass: String,
    response: Option<reqwest::Response>,
    status: u16,
    headers: Vec<HttpHeader>,
    /// Хвост последнего куска, если он больше буфера вызывающего.
    pending: Vec<u8>,
    pending_offset: usize,
}

impl ReqwestTransport {
    pub fn new() -> Result<Self, TransportError> {
        Self::with_settings(TransportSettings::default())
    }

    pub fn with_settings(settings: TransportSettings) -> Result<Self, TransportError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| {
                TransportError::new(
                    HttpErrorKind::Unknown,
                    format!("не удалось запустить сетевой рантайм: {error}"),
                )
            })?;
        let direct = build_client(&settings, None)?;
        Ok(Self {
            runtime,
            settings,
            direct,
            proxied: None,
            proxy: None,
            bypass: String::new(),
            response: None,
            status: 0,
            headers: Vec::new(),
            pending: Vec::new(),
            pending_offset: 0,
        })
    }

    /// Меняет таймауты и агента. Клиенты пересобираются: `reqwest` не умеет
    /// менять их на лету, а запросов в этот момент ещё нет.
    pub fn set_settings(&mut self, settings: TransportSettings) -> Result<(), TransportError> {
        self.direct = build_client(&settings, None)?;
        self.proxied = match self.proxy.clone() {
            Some(proxy) => Some(build_client(&settings, Some(&proxy))?),
            None => None,
        };
        self.settings = settings;
        Ok(())
    }

    /// Пустая строка — прямое соединение. Строка разбирается ядром, поэтому
    /// ошибка здесь означает ровно то же, что и в настройках.
    pub fn set_proxy(&mut self, proxy: &str) -> Result<(), TransportError> {
        if proxy.trim().is_empty() {
            self.proxy = None;
            self.proxied = None;
            return Ok(());
        }
        let spec = parse_proxy(proxy).map_err(|error| {
            TransportError::new(
                HttpErrorKind::ProxyError,
                format!("неверный прокси: {error}"),
            )
        })?;
        let url = proxy_url(&spec.mode, &spec.host, spec.port).ok_or_else(|| {
            TransportError::new(HttpErrorKind::ProxyError, "неверный адрес прокси")
        })?;
        let client = build_client(&self.settings, Some(&url))?;
        self.proxy = Some(url);
        self.proxied = Some(client);
        Ok(())
    }

    /// Список хостов, которые ходят мимо прокси: `127.0.0.1;localhost;192.168.*`.
    pub fn set_proxy_bypass(&mut self, bypass: &str) {
        self.bypass = bypass.to_owned();
    }

    fn client_for(&self, request_url: &str) -> &reqwest::Client {
        let Some(proxied) = self.proxied.as_ref() else {
            return &self.direct;
        };
        if self.bypass.is_empty() {
            return proxied;
        }
        let host = parse_url(request_url)
            .map(|url| url.host)
            .unwrap_or_default();
        if host.is_empty() || proxy_bypass_matches(&host, &self.bypass) {
            &self.direct
        } else {
            proxied
        }
    }
}

impl Transport for ReqwestTransport {
    fn open(&mut self, request: &HttpRequest) -> Result<(), TransportError> {
        self.close();

        let method = match request.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Head => reqwest::Method::HEAD,
            HttpMethod::Post => reqwest::Method::POST,
        };

        let mut builder = self
            .client_for(&request.url)
            .request(method, &request.url)
            .headers(headers_from(&request.headers)?);
        if !request.body.is_empty() {
            builder = builder.body(request.body.clone());
        }

        let response = self
            .runtime
            .block_on(builder.send())
            .map_err(|error| map_error(&error, Phase::Send))?;
        self.status = response.status().as_u16();
        self.headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                HttpHeader::new(
                    name.as_str(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        self.response = Some(response);
        self.pending.clear();
        self.pending_offset = 0;
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError> {
        if buffer.is_empty() {
            return Ok(0);
        }
        // Хвост прошлого куска, не влезший в буфер.
        if self.pending_offset < self.pending.len() {
            let rest = &self.pending[self.pending_offset..];
            let take = rest.len().min(buffer.len());
            buffer[..take].copy_from_slice(&rest[..take]);
            self.pending_offset += take;
            return Ok(take);
        }

        let Some(response) = self.response.as_mut() else {
            return Err(TransportError::new(
                HttpErrorKind::ConnectionLost,
                HttpErrorKind::ConnectionLost.message(0),
            ));
        };
        let timeout = self.settings.read_timeout;
        loop {
            let chunk = if timeout.is_zero() {
                self.runtime.block_on(response.chunk())
            } else {
                self.runtime
                    .block_on(async { tokio::time::timeout(timeout, response.chunk()).await })
                    .map_err(|_| {
                        TransportError::new(
                            HttpErrorKind::ReceiveTimeout,
                            HttpErrorKind::ReceiveTimeout.message(0),
                        )
                    })?
            };
            let chunk = chunk.map_err(|error| map_error(&error, Phase::Read))?;

            let Some(bytes) = chunk else {
                return Ok(0);
            };
            if bytes.is_empty() {
                continue; // пустой кусок — не конец тела
            }
            // Копируем сразу в буфер; в `pending` уходит только невлезший хвост.
            let take = bytes.len().min(buffer.len());
            buffer[..take].copy_from_slice(&bytes[..take]);
            self.pending.clear();
            self.pending.extend_from_slice(&bytes[take..]);
            self.pending_offset = 0;
            return Ok(take);
        }
    }

    fn status(&self) -> u16 {
        self.status
    }

    fn header(&self, name: &str) -> Option<String> {
        header_value(&self.headers, name).map(str::to_owned)
    }

    fn headers(&self) -> Vec<HttpHeader> {
        self.headers.clone()
    }

    fn close(&mut self) {
        self.response = None;
        self.pending.clear();
        self.pending_offset = 0;
    }
}

/// Где случилась ошибка: при отправке таймаут — это соединение, при чтении —
/// приём данных.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Send,
    Read,
}

fn build_client(
    settings: &TransportSettings,
    proxy: Option<&str>,
) -> Result<reqwest::Client, TransportError> {
    // Редиректы — политика `HttpClient` (лимит, POST→GET, токены на чужой хост).
    // Без `Policy::none()` reqwest проходит их сам и клиент никогда не видит 3xx.
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(settings.connect_timeout)
        .user_agent(settings.user_agent.clone());
    builder = match proxy {
        Some(proxy) => {
            builder.proxy(reqwest::Proxy::all(proxy).map_err(|error| invalid_builder(&error))?)
        }
        // Прямое соединение не должно подхватывать переменные окружения.
        None => builder.no_proxy(),
    };
    builder.build().map_err(|error| invalid_builder(&error))
}

fn invalid_builder(error: &reqwest::Error) -> TransportError {
    TransportError::new(
        HttpErrorKind::Unknown,
        format!("не удалось настроить HTTP-клиент: {error}"),
    )
}

/// Адрес прокси для `reqwest`. SOCKS5 идёт как `socks5h`: имя хоста разрешает
/// прокси, иначе DNS-запросы утекали бы мимо него.
fn proxy_url(mode: &ProxyMode, host: &str, port: u16) -> Option<String> {
    let scheme = match mode {
        ProxyMode::Direct => return None,
        ProxyMode::Http => "http",
        ProxyMode::Socks5 => "socks5h",
    };
    if host.is_empty() || port == 0 {
        return None;
    }
    // Ядро отдаёт IPv6 без скобок; в URL они обязательны.
    if host.contains(':') && !host.starts_with('[') {
        return Some(format!("{scheme}://[{host}]:{port}"));
    }
    Some(format!("{scheme}://{host}:{port}"))
}

fn headers_from(headers: &[HttpHeader]) -> Result<HeaderMap, TransportError> {
    let mut map = HeaderMap::with_capacity(headers.len());
    for header in headers {
        let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|_| {
            TransportError::new(
                HttpErrorKind::Unknown,
                format!("неверное имя заголовка: {}", header.name),
            )
        })?;
        let value = HeaderValue::from_str(&header.value).map_err(|_| {
            TransportError::new(
                HttpErrorKind::Unknown,
                format!("неверное значение заголовка: {}", header.name),
            )
        })?;
        map.append(name, value);
    }
    Ok(map)
}

/// Вид ошибки `reqwest`. Текст общий, без URL: в адресе бывают токены, а
/// сообщение попадает и в интерфейс, и в журнал.
fn map_error(error: &reqwest::Error, phase: Phase) -> TransportError {
    let kind = classify(error, phase);
    TransportError::new(kind, kind.message(0))
}

fn classify(error: &reqwest::Error, phase: Phase) -> HttpErrorKind {
    if error.is_builder() {
        return HttpErrorKind::InvalidUrl;
    }
    let details = source_chain(error);
    if error.is_connect() || error.is_timeout() {
        if details.contains("dns") || details.contains("failed to lookup address") {
            return HttpErrorKind::DnsError;
        }
        if details.contains("proxy") {
            return HttpErrorKind::ProxyError;
        }
        return match phase {
            Phase::Send => HttpErrorKind::ConnectTimeout,
            Phase::Read => HttpErrorKind::ReceiveTimeout,
        };
    }
    if details.contains("tls")
        || details.contains("certificate")
        || details.contains("handshake")
        || details.contains("invalid peer")
    {
        return HttpErrorKind::TlsError;
    }
    if details.contains("proxy") {
        return HttpErrorKind::ProxyError;
    }
    HttpErrorKind::ConnectionLost
}

/// Все причины ошибки одной строкой в нижнем регистре: `reqwest` прячет DNS и
/// TLS в цепочке `source`, а не в верхнем уровне.
fn source_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string().to_ascii_lowercase();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push(' ');
        text.push_str(&cause.to_string().to_ascii_lowercase());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_url_keeps_socks_host_resolution() {
        assert_eq!(proxy_url(&ProxyMode::Direct, "127.0.0.1", 40_000), None);
        assert_eq!(
            proxy_url(&ProxyMode::Http, "127.0.0.1", 40_000).as_deref(),
            Some("http://127.0.0.1:40000")
        );
        assert_eq!(
            proxy_url(&ProxyMode::Socks5, "proxy.test", 1080).as_deref(),
            Some("socks5h://proxy.test:1080")
        );
        assert_eq!(proxy_url(&ProxyMode::Http, "", 80), None);
        assert_eq!(
            proxy_url(&ProxyMode::Socks5, "::1", 1080).as_deref(),
            Some("socks5h://[::1]:1080")
        );
    }

    #[test]
    fn bypass_rules_match_core() {
        // Обход по правилам ядра выбирает прямое соединение.
        assert!(proxy_bypass_matches("127.0.0.1", "127.0.0.1;localhost"));
        assert!(proxy_bypass_matches("localhost", "127.0.0.1;localhost"));
        assert!(!proxy_bypass_matches(
            "api.deezer.com",
            "127.0.0.1;localhost"
        ));
    }

    #[test]
    fn invalid_proxy_is_rejected_before_network() {
        let mut transport = ReqwestTransport::new().expect("клиент создаётся");
        let error = transport
            .set_proxy("ftp://proxy.test:21")
            .expect_err("неверная схема не проходит");
        assert_eq!(error.kind, HttpErrorKind::ProxyError);
        assert!(transport.proxied.is_none());

        // Пустая строка возвращает прямое соединение.
        transport.set_proxy("").expect("прямое соединение");
        assert!(transport.proxy.is_none());
    }

    #[test]
    fn headers_are_checkable_before_request() {
        let headers = [
            HttpHeader::new("Content-Type", "audio/mpeg"),
            HttpHeader::new("X-Trace", "abc"),
        ];
        let map = headers_from(&headers).expect("заголовки собираются");
        assert_eq!(map.len(), 2);
        // Неверное имя заголовка не должно доходить до сети.
        let bad = [HttpHeader::new("Bad Name", "x")];
        assert!(headers_from(&bad).is_err());
    }

    /// Настоящий reqwest не должен ходить по редиректам сам: иначе политика
    /// `HttpClient` мертва. Сервер на localhost, без интернета.
    #[test]
    fn transport_returns_redirect_as_is() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("порт свободен");
        let address = listener.local_addr().expect("адрес сервера");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("соединение");
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: /moved\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        });

        let mut transport = ReqwestTransport::new().expect("клиент создаётся");
        let request = HttpRequest {
            url: format!("http://{address}/old"),
            ..HttpRequest::default()
        };
        transport.open(&request).expect("ответ получен");
        assert_eq!(transport.status(), 302);
        assert_eq!(transport.header("location").as_deref(), Some("/moved"));
        transport.close();
        server.join().expect("сервер завершился");
    }

    #[test]
    fn transport_reads_body_with_read_timeout() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("порт открылся");
        let address = listener.local_addr().expect("адрес известен");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("соединение принято");
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
            );
        });

        let mut transport = ReqwestTransport::new().expect("клиент создаётся");
        let request = HttpRequest {
            url: format!("http://{address}/body"),
            ..HttpRequest::default()
        };
        transport.open(&request).expect("запрос отправлен");
        assert_eq!(transport.status(), 200);
        let mut body = Vec::new();
        let mut buffer = [0u8; 16];
        loop {
            let read = transport.read(&mut buffer).expect("тело прочитано");
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read]);
        }
        transport.close();
        server.join().expect("сервер завершился");
        assert_eq!(body, b"hello");
    }
}
