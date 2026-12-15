//! Сетевой слой: политика запросов, ретраи, редиректы, лимиты ответа, прогресс
//! и отмена. Настоящая сеть живёт в транспорте (`transport.rs`), поэтому вся эта
//! логика проверяется без интернета — на подставном транспорте.
//!
//! Порт `src/net/http_client.{h,cpp}`. Отличие от C++ только в форме: вместо
//! `bool` с выходным `error` — [`Result`], вместо объектов с `valid` — типы,
//! которые нельзя построить неверными.

use std::collections::hash_map::RandomState;
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::url::{QueryParam, build_query, parse_url, resolve_redirect};

/// Размер куска чтения. Тело никогда не забирается целиком одним `read`.
const CHUNK_SIZE: usize = 64 * 1024;
/// Редиректов по умолчанию, если `HttpOptions::max_redirects` = 0.
const DEFAULT_MAX_REDIRECTS: u16 = 5;
/// Дольше этого `Retry-After` не ждём: сервер может попросить и час.
const MAX_RETRY_AFTER_MS: u64 = 60_000;
/// Заголовки, которые не уходят на чужой хост после редиректа.
const SENSITIVE_HEADERS: [&str; 3] = ["Authorization", "Cookie", "Proxy-Authorization"];

/// Причина сбоя запроса. Каждому виду соответствует своё понятное сообщение:
/// пользователь должен видеть, что именно сломалось.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpErrorKind {
    #[default]
    None,
    InvalidUrl,
    DnsError,
    ConnectTimeout,
    ReceiveTimeout,
    TlsError,
    ConnectionLost,
    ProxyError,
    NotFound,
    ClientError,
    RateLimited,
    ServerError,
    ResponseTooLarge,
    Cancelled,
    FileError,
    Unknown,
}

impl HttpErrorKind {
    /// Имя вида ошибки для журнала.
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::InvalidUrl => "invalid-url",
            Self::DnsError => "dns",
            Self::ConnectTimeout => "connect-timeout",
            Self::ReceiveTimeout => "receive-timeout",
            Self::TlsError => "tls",
            Self::ConnectionLost => "connection-lost",
            Self::ProxyError => "proxy",
            Self::NotFound => "not-found",
            Self::ClientError => "client-error",
            Self::RateLimited => "rate-limited",
            Self::ServerError => "server-error",
            Self::ResponseTooLarge => "response-too-large",
            Self::Cancelled => "cancelled",
            Self::FileError => "file-error",
            Self::Unknown => "unknown",
        }
    }

    /// Текст ошибки для интерфейса и журнала. `status` — код ответа, если был.
    pub fn message(self, status: u16) -> String {
        match self {
            Self::None => String::new(),
            Self::InvalidUrl => "неверный адрес".to_owned(),
            Self::DnsError => "сервер не найден".to_owned(),
            Self::ConnectTimeout => "превышено время ожидания соединения".to_owned(),
            Self::ReceiveTimeout => "сервер не отдал данные вовремя".to_owned(),
            Self::TlsError => "ошибка защищённого соединения".to_owned(),
            Self::ConnectionLost => "соединение оборвалось".to_owned(),
            Self::ProxyError => "прокси не отвечает".to_owned(),
            Self::NotFound => "не найдено (404)".to_owned(),
            Self::ClientError => "запрос отклонён (4xx)".to_owned(),
            Self::RateLimited => "слишком много запросов (429)".to_owned(),
            Self::ServerError => "ошибка сервера (5xx)".to_owned(),
            Self::ResponseTooLarge => "ответ слишком большой".to_owned(),
            Self::Cancelled => "загрузка отменена".to_owned(),
            Self::FileError => "не удалось записать файл".to_owned(),
            Self::Unknown => {
                if status > 0 {
                    format!("ошибка сети ({status})")
                } else {
                    "ошибка сети".to_owned()
                }
            }
        }
    }

    /// Повторять ли запрос при такой ошибке.
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::ConnectTimeout
                | Self::ReceiveTimeout
                | Self::ConnectionLost
                | Self::DnsError
                | Self::RateLimited
                | Self::ServerError
        )
    }
}

/// Вид ошибки по коду ответа: 404, 429, 4xx, 5xx.
pub fn error_kind_for_status(status: u16) -> HttpErrorKind {
    match status {
        404 => HttpErrorKind::NotFound,
        429 => HttpErrorKind::RateLimited,
        500.. => HttpErrorKind::ServerError,
        400.. => HttpErrorKind::ClientError,
        _ => HttpErrorKind::None,
    }
}

/// Ошибка запроса: вид, текст для человека и код ответа, если он был.
#[derive(Clone, Debug, Error)]
#[error("{message}")]
pub struct HttpError {
    pub kind: HttpErrorKind,
    pub message: String,
    pub status: u16,
    /// Сколько сервер просил подождать (`Retry-After`), мс; не больше минуты.
    pub retry_after_ms: Option<u64>,
}

impl HttpError {
    fn new(kind: HttpErrorKind, status: u16) -> Self {
        Self::with_message(kind, status, kind.message(status))
    }

    fn with_message(kind: HttpErrorKind, status: u16, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            status,
            retry_after_ms: None,
        }
    }
}

/// Ошибка транспорта: запрос не ушёл или чтение оборвалось.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct TransportError {
    pub kind: HttpErrorKind,
    pub message: String,
}

impl TransportError {
    pub fn new(kind: HttpErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

impl HttpHeader {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpMethod {
    #[default]
    Get,
    Head,
    Post,
}

impl HttpMethod {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
        }
    }

    const fn is_idempotent(self) -> bool {
        matches!(self, Self::Get | Self::Head)
    }
}

/// Запрос в том виде, в каком его видит транспорт: заголовки и тело уже
/// собраны политикой клиента.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<HttpHeader>,
    pub body: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<HttpHeader>,
    /// Тело в памяти; у `download` пустое — оно на диске.
    pub body: String,
}

impl HttpResponse {
    /// Значение заголовка без учёта регистра имени.
    pub fn header_value(&self, name: &str) -> Option<&str> {
        header_value(&self.headers, name)
    }
}

/// Разбор сырого блока заголовков: строки `Name: value`.
pub fn parse_header_block(raw: &str) -> Vec<HttpHeader> {
    let mut headers = Vec::new();
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break; // дальше идёт тело ответа, а не заголовки
        }
        let Some(colon) = line.find(':') else {
            continue;
        };
        let name = line[..colon].trim_matches([' ', '\t']);
        let value = line[colon + 1..].trim_matches([' ', '\t']);
        if name.is_empty() {
            continue;
        }
        headers.push(HttpHeader::new(name, value));
    }
    headers
}

/// Значение заголовка без учёта регистра имени. Первое совпадение.
pub fn header_value<'a>(headers: &'a [HttpHeader], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

pub fn header_has(headers: &[HttpHeader], name: &str) -> bool {
    headers
        .iter()
        .any(|header| header.name.eq_ignore_ascii_case(name))
}

/// Разобранный `Content-Range`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub first: u64,
    pub last: u64,
    /// `None` — размер неизвестен (`bytes 0-0/*`).
    pub total: Option<u64>,
}

/// `Content-Range: bytes 100-199/12345` — начало, конец и размер.
pub fn parse_content_range(header: &str) -> Option<ContentRange> {
    let text = header.trim_start_matches([' ', '\t']);
    let text = text.strip_prefix("bytes ")?;
    let slash = text.find('/')?;
    let (range, size) = (&text[..slash], &text[slash + 1..]);
    let dash = range.find('-')?;

    let first = parse_number(&range[..dash])?;
    let last = parse_number(&range[dash + 1..])?;
    let total = if size == "*" {
        None
    } else {
        Some(parse_number(size)?)
    };
    Some(ContentRange { first, last, total })
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    Some(value)
}

/// `Content-Length` в заголовке может идти с хвостом; берём ведущие цифры.
/// Не число — размер неизвестен, это не ошибка запроса.
fn parse_length(text: &str) -> u64 {
    let digits = text.trim_start();
    let mut value: u64 = 0;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        let Some(next) = value
            .checked_mul(10)
            .and_then(|value| value.checked_add(u64::from(byte - b'0')))
        else {
            return 0;
        };
        value = next;
    }
    value
}

/// Диапазон для заголовка `Range`: `bytes=100-199`.
pub fn format_range_header(first: u64, last: Option<u64>) -> String {
    let mut out = format!("bytes={first}-");
    if let Some(last) = last {
        out.push_str(&last.to_string());
    }
    out
}

/// Единственное место, где живёт настоящая сеть. Реализация — `reqwest`;
/// тесты подставляют свой транспорт и работают офлайн. Транспорт не ходит
/// по редиректам сам: это политика [`HttpClient`].
pub trait Transport {
    /// Открывает соединение и отправляет запрос.
    fn open(&mut self, request: &HttpRequest) -> Result<(), TransportError>;
    /// Читает следующий кусок тела. `0` — конец.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError>;
    fn status(&self) -> u16;
    fn header(&self, name: &str) -> Option<String>;
    fn headers(&self) -> Vec<HttpHeader>;
    fn close(&mut self);
}

/// Настройки клиента. Таймауты соединения и чтения живут в транспорте
/// ([`TransportSettings`](crate::transport::TransportSettings)).
pub struct HttpSettings {
    /// Общий бюджет запроса вместе с повторами; 0 — без ограничения.
    pub request_budget_ms: u64,
    /// Повторов после первой попытки.
    pub retries: u32,
    /// Задержки 1 с, 2 с, 4 с… плюс до 25 % случайного разброса.
    pub retry_base_delay_ms: u64,
    pub user_agent: String,
    pub accept: String,
    /// Лимит тела в памяти. На `download` не действует.
    pub max_body_bytes: usize,
    /// Пауза перед повтором, мс. По умолчанию — сон, в тестах подменяется.
    pub wait_before_retry: Option<Box<dyn FnMut(u64)>>,
}

impl Default for HttpSettings {
    fn default() -> Self {
        Self {
            request_budget_ms: 120_000,
            retries: 3,
            retry_base_delay_ms: 1_000,
            user_agent: "SLMM/1.0".to_owned(),
            accept: "*/*".to_owned(),
            max_body_bytes: 8 << 20,
            wait_before_retry: None,
        }
    }
}

/// Параметры одного запроса.
pub struct HttpOptions {
    pub headers: Vec<HttpHeader>,
    pub body: String,
    /// Непустой — уходит как `application/x-www-form-urlencoded`.
    pub form: Vec<QueryParam>,
    pub range_start: Option<u64>,
    /// Включительно; `None` — до конца.
    pub range_end: Option<u64>,
    /// 0 — взять из настроек (у `download` — без лимита).
    pub max_body_bytes: usize,
    pub follow_redirects: bool,
    /// 0 — по умолчанию (5).
    pub max_redirects: u16,
    /// `true` — запрос прервать.
    pub cancelled: Option<Box<dyn Fn() -> bool>>,
    /// Прогресс: получено байт и всего байт (0 — размер неизвестен).
    pub progress: Option<Box<dyn FnMut(u64, u64)>>,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            headers: Vec::new(),
            body: String::new(),
            form: Vec::new(),
            range_start: None,
            range_end: None,
            max_body_bytes: 0,
            follow_redirects: true,
            max_redirects: 0,
            cancelled: None,
            progress: None,
        }
    }
}

/// Тело ответа: байты в памяти или файл на диске.
enum BodySink {
    Memory(Vec<u8>),
    File {
        path: PathBuf,
        file: Option<File>,
        /// Уже записано: с этого места повтор просит докачку.
        written: u64,
    },
}

impl BodySink {
    /// Сколько байт не нужно качать заново. Память всегда с нуля.
    fn resume_offset(&self) -> u64 {
        match self {
            Self::Memory(_) => 0,
            Self::File { written, .. } => *written,
        }
    }

    /// Начало тела: `append` — дописать к скачанному, иначе начать заново.
    fn begin(&mut self, append: bool) -> std::io::Result<()> {
        match self {
            Self::Memory(bytes) => bytes.clear(),
            Self::File {
                path,
                file,
                written,
            } => {
                *file = None; // старый дескриптор закрывается до нового open
                let mut open = OpenOptions::new();
                if append {
                    open.append(true).truncate(false);
                } else {
                    open.write(true).truncate(true);
                    *written = 0;
                }
                *file = Some(open.create(true).open(path.as_path())?);
            }
        }
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Memory(bytes) => bytes.extend_from_slice(data),
            Self::File {
                file: Some(file),
                written,
                ..
            } => {
                file.write_all(data)?;
                *written += data.len() as u64;
            }
            Self::File { file: None, .. } => {
                return Err(std::io::Error::other("файл не открыт"));
            }
        }
        Ok(())
    }
}

/// HTTP-клиент поверх подменяемого транспорта.
pub struct HttpClient<'t> {
    transport: &'t mut dyn Transport,
    settings: HttpSettings,
}

impl<'t> HttpClient<'t> {
    pub fn new(transport: &'t mut dyn Transport, settings: HttpSettings) -> Self {
        Self {
            transport,
            settings,
        }
    }

    pub fn get(&mut self, url: &str, options: HttpOptions) -> Result<HttpResponse, HttpError> {
        self.fetch(HttpMethod::Get, url, String::new(), options)
    }

    pub fn head(&mut self, url: &str, options: HttpOptions) -> Result<HttpResponse, HttpError> {
        self.fetch(HttpMethod::Head, url, String::new(), options)
    }

    pub fn post(
        &mut self,
        url: &str,
        body: &str,
        options: HttpOptions,
    ) -> Result<HttpResponse, HttpError> {
        self.fetch(HttpMethod::Post, url, body.to_owned(), options)
    }

    /// Скачивание в файл. При повторе докачивает с места обрыва через
    /// `Range`, если сервер умеет (тогда `status` = 206), иначе качает заново.
    /// Лимит размера — только `options.max_body_bytes`. При сбое файл удаляется.
    pub fn download(
        &mut self,
        url: &str,
        path: &Path,
        mut options: HttpOptions,
    ) -> Result<HttpResponse, HttpError> {
        // Докачка считает байты файла, а не сжатого потока.
        options
            .headers
            .push(HttpHeader::new("Accept-Encoding", "identity"));
        let request = HttpRequest {
            url: url.to_owned(),
            ..HttpRequest::default()
        };
        let mut sink = BodySink::File {
            path: path.to_owned(),
            file: None,
            written: 0,
        };
        let limit = options.max_body_bytes;
        let result = self.run(&request, &mut options, &mut sink, limit);
        // Файл закрывается до удаления: на Windows открытый файл не удалить.
        drop(sink);
        if result.is_err() {
            // Недокачанный файл потом не отличить от целого.
            let _ = std::fs::remove_file(path);
        }
        result
    }

    fn fetch(
        &mut self,
        method: HttpMethod,
        url: &str,
        body: String,
        mut options: HttpOptions,
    ) -> Result<HttpResponse, HttpError> {
        let mut request = HttpRequest {
            method,
            url: url.to_owned(),
            headers: Vec::new(),
            body,
        };
        if !options.body.is_empty() {
            request.body = std::mem::take(&mut options.body);
        }
        if !options.form.is_empty() {
            request.body = build_query(&options.form);
            request.headers.push(HttpHeader::new(
                "Content-Type",
                "application/x-www-form-urlencoded",
            ));
        }
        let limit = match options.max_body_bytes {
            0 => self.settings.max_body_bytes,
            limit => limit,
        };
        let mut sink = BodySink::Memory(Vec::new());
        let mut response = self.run(&request, &mut options, &mut sink, limit)?;
        if let BodySink::Memory(bytes) = sink {
            response.body = String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
        }
        Ok(response)
    }

    /// Попытки с повторами. Повторяются только идемпотентные запросы и
    /// только пока пауза влезает в общий бюджет.
    fn run(
        &mut self,
        request: &HttpRequest,
        options: &mut HttpOptions,
        sink: &mut BodySink,
        limit: usize,
    ) -> Result<HttpResponse, HttpError> {
        parse_url(&request.url)
            .filter(|url| !url.opaque && !url.host.is_empty())
            .ok_or_else(|| HttpError::new(HttpErrorKind::InvalidUrl, 0))?;

        let attempts = self.settings.retries.saturating_add(1);
        let budget = Duration::from_millis(self.settings.request_budget_ms);
        let started = Instant::now();

        for index in 0..attempts {
            let mut response = HttpResponse::default();
            let mut error = match self.attempt(request, options, sink, limit, &mut response) {
                Ok(()) => return Ok(response),
                Err(error) => error,
            };
            // Источникам нужно знать, сколько ждать после 429, даже без повторов.
            error.retry_after_ms = response
                .header_value("Retry-After")
                .and_then(parse_retry_after);
            if !request.method.is_idempotent()
                || !error.kind.is_retryable()
                || index + 1 >= attempts
            {
                return Err(error);
            }

            let mut delay = backoff(self.settings.retry_base_delay_ms, index);
            if let Some(after) = error.retry_after_ms {
                delay = delay.max(after);
            }
            // Пауза не влезает в бюджет: ждать бессмысленно, отдаём причину сразу.
            if !budget.is_zero() && started.elapsed() + Duration::from_millis(delay) >= budget {
                return Err(error);
            }
            match self.settings.wait_before_retry.as_mut() {
                Some(wait) => wait(delay),
                None => std::thread::sleep(Duration::from_millis(delay)),
            }
        }
        Err(HttpError::new(HttpErrorKind::Unknown, 0)) // сюда не доходим: attempts >= 1
    }

    /// Одна попытка: редиректы, затем тело.
    fn attempt(
        &mut self,
        request: &HttpRequest,
        options: &mut HttpOptions,
        sink: &mut BodySink,
        limit: usize,
        response: &mut HttpResponse,
    ) -> Result<(), HttpError> {
        let max_redirects = match options.max_redirects {
            0 => DEFAULT_MAX_REDIRECTS,
            max => max,
        };
        // Свой диапазон вызывающего важнее докачки.
        let resume = if options.range_start.is_some() {
            0
        } else {
            sink.resume_offset()
        };
        let origin = host_of(&request.url);
        let mut current = request.clone();
        let mut redirects: u16 = 0;

        loop {
            if is_cancelled(options) {
                return Err(HttpError::new(HttpErrorKind::Cancelled, 0));
            }
            let mut outgoing = current.clone();
            let cross_host = host_of(&current.url) != origin;
            apply_headers(&mut outgoing, options, &self.settings, resume, cross_host);

            self.transport
                .open(&outgoing)
                .map_err(|error| HttpError::with_message(error.kind, 0, error.message))?;
            let status = self.transport.status();
            response.status = status;
            response.headers = self.transport.headers();

            if !(options.follow_redirects && is_redirect_status(status)) {
                let result = self.read_body(status, options, sink, limit, resume, response);
                self.transport.close();
                return result;
            }

            let location = self.transport.header("Location").unwrap_or_default();
            self.transport.close();
            if redirects >= max_redirects {
                return Err(HttpError::with_message(
                    HttpErrorKind::Unknown,
                    status,
                    "слишком много редиректов",
                ));
            }
            if location.is_empty() {
                return Err(HttpError::with_message(
                    HttpErrorKind::Unknown,
                    status,
                    "сервер ответил редиректом без адреса",
                ));
            }
            let next = resolve_redirect(&current.url, &location);
            if next == current.url {
                return Err(HttpError::with_message(
                    HttpErrorKind::Unknown,
                    status,
                    "редирект ведёт на тот же адрес",
                ));
            }
            // 303 и 301/302 для POST превращают запрос в GET без тела.
            if status == 303 || (matches!(status, 301 | 302) && current.method == HttpMethod::Post)
            {
                current.method = HttpMethod::Get;
                current.body.clear();
                current
                    .headers
                    .retain(|header| !header.name.eq_ignore_ascii_case("Content-Type"));
            }
            current.url = next;
            redirects += 1;
        }
    }

    /// Тело ответа в `sink`. Ошибка 4xx/5xx тело не читает и файл не трогает:
    /// скачанное раньше пригодится для докачки.
    fn read_body(
        &mut self,
        status: u16,
        options: &mut HttpOptions,
        sink: &mut BodySink,
        limit: usize,
        resume: u64,
        response: &HttpResponse,
    ) -> Result<(), HttpError> {
        if status >= 400 {
            return Err(HttpError::new(error_kind_for_status(status), status));
        }
        let resumed = resume > 0 && status == 206;
        if resumed {
            let first = response
                .header_value("Content-Range")
                .and_then(parse_content_range)
                .map(|range| range.first);
            if first != Some(resume) {
                return Err(HttpError::with_message(
                    HttpErrorKind::Unknown,
                    status,
                    "сервер вернул не тот кусок файла",
                ));
            }
        }
        sink.begin(resumed).map_err(file_error)?;

        let mut received = if resumed { resume } else { 0 };
        let total = match response.header_value("Content-Length").map(parse_length) {
            Some(length) if length > 0 => received + length,
            _ => 0,
        };
        let mut buffer = vec![0u8; CHUNK_SIZE];
        loop {
            if is_cancelled(options) {
                return Err(HttpError::new(HttpErrorKind::Cancelled, 0));
            }
            let got = self
                .transport
                .read(&mut buffer)
                .map_err(|error| HttpError::with_message(error.kind, status, error.message))?;
            if got == 0 {
                return Ok(());
            }
            let chunk = &buffer[..got.min(CHUNK_SIZE)];
            received += chunk.len() as u64;
            if limit > 0 && received > limit as u64 {
                return Err(HttpError::new(HttpErrorKind::ResponseTooLarge, status));
            }
            sink.write(chunk).map_err(file_error)?;
            if let Some(progress) = options.progress.as_mut() {
                progress(received, total);
            }
        }
    }
}

/// Задержка перед повтором `index` (с нуля): base·2^index плюс до 25 %
/// разброса, чтобы клиенты после общего сбоя не били в сервер хором.
fn backoff(base: u64, index: u32) -> u64 {
    let delay = base.saturating_mul(1u64.checked_shl(index).unwrap_or(u64::MAX));
    let spread = delay / 4;
    if spread == 0 {
        return delay;
    }
    // Случайное число без зависимостей: ключи `RandomState` случайны.
    let random = RandomState::new().build_hasher().finish();
    delay.saturating_add(random % (spread + 1))
}

/// `Retry-After` в секундах → миллисекунды. Дату вместо секунд не разбираем.
fn parse_retry_after(value: &str) -> Option<u64> {
    let seconds: u64 = value.trim().parse().ok()?;
    Some(seconds.saturating_mul(1_000).min(MAX_RETRY_AFTER_MS))
}

fn host_of(url: &str) -> Option<String> {
    parse_url(url).map(|url| url.host.to_ascii_lowercase())
}

fn file_error(error: std::io::Error) -> HttpError {
    HttpError::with_message(
        HttpErrorKind::FileError,
        0,
        format!("не удалось записать файл: {error}"),
    )
}

fn is_cancelled(options: &HttpOptions) -> bool {
    options
        .cancelled
        .as_ref()
        .is_some_and(|cancelled| cancelled())
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn set_header(headers: &mut Vec<HttpHeader>, name: &str, value: &str) {
    match headers
        .iter_mut()
        .find(|header| header.name.eq_ignore_ascii_case(name))
    {
        Some(header) => header.value = value.to_owned(),
        None => headers.push(HttpHeader::new(name, value)),
    }
}

/// Заголовки попытки. На чужой хост после редиректа токены и куки не уходят.
fn apply_headers(
    request: &mut HttpRequest,
    options: &HttpOptions,
    settings: &HttpSettings,
    resume: u64,
    cross_host: bool,
) {
    if !settings.user_agent.is_empty() {
        set_header(&mut request.headers, "User-Agent", &settings.user_agent);
    }
    if !settings.accept.is_empty() {
        set_header(&mut request.headers, "Accept", &settings.accept);
    }
    for header in &options.headers {
        let sensitive = SENSITIVE_HEADERS
            .iter()
            .any(|name| header.name.eq_ignore_ascii_case(name));
        if !(cross_host && sensitive) {
            set_header(&mut request.headers, &header.name, &header.value);
        }
    }
    let range = if resume > 0 {
        Some((resume, None))
    } else {
        options.range_start.map(|first| (first, options.range_end))
    };
    if let Some((first, last)) = range {
        set_header(
            &mut request.headers,
            "Range",
            &format_range_header(first, last),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Clone)]
    struct FakeStep {
        status: u16,
        headers: Vec<HttpHeader>,
        body: Vec<u8>,
        fail: Option<TransportError>,
        /// Обрыв после того, как тело отдано.
        read_fail: Option<TransportError>,
        /// 0 — отдать тело целиком.
        chunk_size: usize,
    }

    impl Default for FakeStep {
        fn default() -> Self {
            Self {
                status: 200,
                headers: Vec::new(),
                body: Vec::new(),
                fail: None,
                read_fail: None,
                chunk_size: 0,
            }
        }
    }

    #[derive(Default)]
    struct FakeTransport {
        steps: Vec<FakeStep>,
        requests: Vec<HttpRequest>,
        opened: usize,
        offset: usize,
        status: u16,
        headers: Vec<HttpHeader>,
        body: Vec<u8>,
    }

    impl Transport for FakeTransport {
        fn open(&mut self, request: &HttpRequest) -> Result<(), TransportError> {
            self.requests.push(request.clone());
            if self.opened >= self.steps.len() {
                return Err(TransportError::new(
                    HttpErrorKind::Unknown,
                    "тест: ответов больше нет",
                ));
            }
            let index = self.opened;
            self.opened += 1;
            let step = self.steps[index].clone();
            if let Some(fail) = step.fail {
                return Err(fail);
            }
            self.status = step.status;
            self.headers = step.headers;
            self.body = step.body;
            self.offset = 0;
            Ok(())
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError> {
            if self.opened == 0 {
                return Ok(0);
            }
            let step = &self.steps[self.opened - 1];
            let chunk = step.chunk_size;
            if self.offset >= self.body.len() {
                return step.read_fail.clone().map_or(Ok(0), Err);
            }
            let mut take = buffer.len().min(self.body.len() - self.offset);
            if chunk > 0 {
                take = take.min(chunk);
            }
            buffer[..take].copy_from_slice(&self.body[self.offset..self.offset + take]);
            self.offset += take;
            Ok(take)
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

        fn close(&mut self) {}
    }

    fn fast_settings() -> HttpSettings {
        HttpSettings {
            retries: 3,
            retry_base_delay_ms: 1_000,
            wait_before_retry: Some(Box::new(|_| {})),
            ..HttpSettings::default()
        }
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join("slmm-net-tests").join(name)
    }

    #[test]
    fn headers_are_parsed_case_insensitively() {
        let headers = parse_header_block(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nLocation: https://a.test/x\r\n\r\n",
        );
        assert_eq!(headers.len(), 2);
        assert_eq!(
            header_value(&headers, "content-type"),
            Some("application/json")
        );
        assert_eq!(header_value(&headers, "LOCATION"), Some("https://a.test/x"));
        assert!(header_has(&headers, "Location"));
        assert!(!header_has(&headers, "Range"));
    }

    #[test]
    fn content_range_is_parsed() {
        let range = parse_content_range("bytes 100-199/12345").expect("диапазон разбирается");
        assert_eq!(range.first, 100);
        assert_eq!(range.last, 199);
        assert_eq!(range.total, Some(12_345));

        let range = parse_content_range("bytes 0-0/*").expect("диапазон без размера");
        assert_eq!(range.total, None);
        assert!(parse_content_range("items 1-2/3").is_none());
        assert_eq!(format_range_header(100, Some(199)), "bytes=100-199");
        assert_eq!(format_range_header(100, None), "bytes=100-");
    }

    #[test]
    fn errors_are_classified() {
        assert_eq!(error_kind_for_status(404), HttpErrorKind::NotFound);
        assert_eq!(error_kind_for_status(429), HttpErrorKind::RateLimited);
        assert_eq!(error_kind_for_status(403), HttpErrorKind::ClientError);
        assert_eq!(error_kind_for_status(503), HttpErrorKind::ServerError);
        assert_eq!(error_kind_for_status(200), HttpErrorKind::None);
        assert!(HttpErrorKind::ConnectTimeout.is_retryable());
        assert!(HttpErrorKind::ServerError.is_retryable());
        assert!(!HttpErrorKind::NotFound.is_retryable());
        assert!(!HttpErrorKind::NotFound.message(404).is_empty());
        assert!(!HttpErrorKind::ServerError.message(500).is_empty());
        assert_eq!(HttpMethod::Post.name(), "POST");
    }

    #[test]
    fn client_gets_body_and_sends_own_agent() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 200,
            headers: vec![HttpHeader::new("Content-Type", "application/json")],
            body: br#"{"ok":true}"#.to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .get("https://api.test/track/1", HttpOptions::default())
            .expect("ответ получен");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "{\"ok\":true}");
        assert_eq!(
            response.header_value("content-type"),
            Some("application/json")
        );
        assert_eq!(transport.requests.len(), 1);
        assert_eq!(
            header_value(&transport.requests[0].headers, "User-Agent"),
            Some("SLMM/1.0")
        );
        assert_eq!(
            header_value(&transport.requests[0].headers, "Accept"),
            Some("*/*")
        );
    }

    #[test]
    fn client_reports_invalid_url() {
        let mut transport = FakeTransport::default();
        let mut client = HttpClient::new(&mut transport, fast_settings());
        let error = client
            .get("не адрес", HttpOptions::default())
            .expect_err("неверный адрес не проходит");
        assert!(!error.message.is_empty());
        assert!(transport.opened == 0);
    }

    #[test]
    fn client_retries_idempotent_request() {
        let failure = FakeStep {
            fail: Some(TransportError::new(
                HttpErrorKind::ConnectTimeout,
                "таймаут",
            )),
            ..FakeStep::default()
        };
        let mut transport = FakeTransport::default();
        transport.steps.push(failure.clone());
        transport.steps.push(failure);
        transport.steps.push(FakeStep {
            body: b"ok".to_vec(),
            ..FakeStep::default()
        });

        let delays = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&delays);
        let settings = HttpSettings {
            wait_before_retry: Some(Box::new(move |delay| sink.borrow_mut().push(delay))),
            ..fast_settings()
        };
        let mut client = HttpClient::new(&mut transport, settings);

        let response = client
            .get("https://api.test/x", HttpOptions::default())
            .expect("запрос удался после повторов");
        assert_eq!(response.body, "ok");
        assert_eq!(transport.opened, 3);
        // Удвоение плюс до 25 % разброса.
        let delays = delays.borrow();
        assert_eq!(delays.len(), 2);
        assert!((1_000..=1_250).contains(&delays[0]));
        assert!((2_000..=2_500).contains(&delays[1]));
    }

    #[test]
    fn client_does_not_retry_post() {
        let failure = FakeStep {
            fail: Some(TransportError::new(
                HttpErrorKind::ConnectTimeout,
                "таймаут",
            )),
            ..FakeStep::default()
        };
        let mut transport = FakeTransport::default();
        transport.steps.push(failure.clone());
        transport.steps.push(failure);

        let mut client = HttpClient::new(&mut transport, fast_settings());
        assert!(
            client
                .post(
                    "https://api.test/token",
                    "grant_type=client_credentials",
                    HttpOptions::default()
                )
                .is_err()
        );
        assert_eq!(transport.opened, 1);
    }

    #[test]
    fn client_follows_redirect() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 302,
            headers: vec![HttpHeader::new("Location", "/moved")],
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep {
            body: b"final".to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .get("https://api.test/old", HttpOptions::default())
            .expect("редирект пройден");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "final");
        assert_eq!(transport.requests.len(), 2);
        assert_eq!(transport.requests[1].url, "https://api.test/moved");
    }

    #[test]
    fn client_stops_after_too_many_redirects() {
        let mut transport = FakeTransport::default();
        for _ in 0..8 {
            transport.steps.push(FakeStep {
                status: 302,
                headers: vec![HttpHeader::new("Location", "/next")],
                ..FakeStep::default()
            });
        }

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let error = client
            .get("https://api.test/start", HttpOptions::default())
            .expect_err("бесконечный редирект не проходит");
        assert!(!error.message.is_empty());
        assert!(transport.opened <= 6);
    }

    #[test]
    fn client_keeps_redirect_when_following_is_off() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 302,
            headers: vec![HttpHeader::new("Location", "/moved")],
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let options = HttpOptions {
            follow_redirects: false,
            ..HttpOptions::default()
        };
        let response = client
            .get("https://api.test/old", options)
            .expect("редирект остаётся ответом");
        assert_eq!(response.status, 302);
        assert_eq!(transport.opened, 1);
    }

    #[test]
    fn client_turns_post_redirect_into_get() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 303,
            headers: vec![HttpHeader::new("Location", "/result")],
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep {
            body: b"done".to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .post("https://api.test/submit", "a=1", HttpOptions::default())
            .expect("307/303 проходит");
        assert_eq!(response.body, "done");
        assert_eq!(transport.requests[1].method, HttpMethod::Get);
        assert!(transport.requests[1].body.is_empty());
        assert_eq!(transport.requests[0].body, "a=1");
    }

    #[test]
    fn client_retries_server_error() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 503,
            body: b"busy".to_vec(),
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep {
            status: 200,
            body: b"ok".to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .get("https://api.test/x", HttpOptions::default())
            .expect("5xx повторяется");
        assert_eq!(response.status, 200);
        assert_eq!(transport.opened, 2);
    }

    #[test]
    fn client_head_sends_head_method() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            headers: vec![HttpHeader::new("Content-Length", "10")],
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .head("https://cdn.test/track.mp3", HttpOptions::default())
            .expect("заголовки получены");
        assert_eq!(response.header_value("content-length"), Some("10"));
        assert_eq!(transport.requests[0].method, HttpMethod::Head);
    }

    #[test]
    fn client_reports_http_error() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 404,
            body: b"not found".to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let error = client
            .get("https://api.test/track/404", HttpOptions::default())
            .expect_err("404 — ошибка");
        assert_eq!(error.status, 404);
        assert_eq!(error.kind, HttpErrorKind::NotFound);
        assert!(!error.message.is_empty());
        assert_eq!(transport.opened, 1);
    }

    #[test]
    fn client_enforces_body_limit() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            body: vec![b'x'; 1_000],
            ..FakeStep::default()
        });

        let settings = HttpSettings {
            max_body_bytes: 100,
            ..fast_settings()
        };
        let mut client = HttpClient::new(&mut transport, settings);
        let error = client
            .get("https://api.test/big", HttpOptions::default())
            .expect_err("тело больше лимита");
        assert_eq!(error.kind, HttpErrorKind::ResponseTooLarge);
        assert!(!error.message.is_empty());
    }

    #[test]
    fn client_sends_range_header() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 206,
            headers: vec![HttpHeader::new("Content-Range", "bytes 100-199/1000")],
            body: b"chunk".to_vec(),
            ..FakeStep::default()
        });

        let mut client = HttpClient::new(&mut transport, fast_settings());
        let options = HttpOptions {
            range_start: Some(100),
            range_end: Some(199),
            ..HttpOptions::default()
        };
        let response = client
            .get("https://cdn.test/track.mp3", options)
            .expect("кусок получен");
        assert_eq!(
            header_value(&transport.requests[0].headers, "Range"),
            Some("bytes=100-199")
        );
        assert_eq!(response.status, 206);
    }

    #[test]
    fn client_downloads_to_file_with_progress() {
        let directory = scratch("download");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("папка теста создаётся");
        let target = directory.join("track.mp3");

        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            headers: vec![HttpHeader::new("Content-Length", "10")],
            body: b"0123456789".to_vec(),
            chunk_size: 4,
            ..FakeStep::default()
        });

        let progress = Rc::new(Cell::new((0u64, 0u64)));
        let sink = Rc::clone(&progress);
        let options = HttpOptions {
            progress: Some(Box::new(move |received, total| {
                sink.set((received, total));
            })),
            ..HttpOptions::default()
        };
        let mut client = HttpClient::new(&mut transport, fast_settings());
        client
            .download("https://cdn.test/track.mp3", &target, options)
            .expect("файл скачан");

        assert_eq!(
            std::fs::read(&target).expect("файл читается"),
            b"0123456789"
        );
        assert_eq!(progress.get(), (10, 10));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn client_cancels_download_and_removes_partial_file() {
        let directory = scratch("cancel");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("папка теста создаётся");
        let target = directory.join("track.mp3");

        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            body: vec![b'x'; 64],
            chunk_size: 8,
            ..FakeStep::default()
        });

        let calls = Rc::new(Cell::new(0));
        let sink = Rc::clone(&calls);
        let options = HttpOptions {
            cancelled: Some(Box::new(move || {
                sink.set(sink.get() + 1);
                sink.get() > 2 // отменяем после первых кусков
            })),
            ..HttpOptions::default()
        };
        let mut client = HttpClient::new(&mut transport, fast_settings());
        let error = client
            .download("https://cdn.test/track.mp3", &target, options)
            .expect_err("загрузка отменена");
        assert_eq!(error.kind, HttpErrorKind::Cancelled);
        assert!(!error.message.is_empty());
        assert!(!target.exists());

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn client_stops_on_redirect_chain_over_limit() {
        let mut transport = FakeTransport::default();
        for index in 0..8 {
            transport.steps.push(FakeStep {
                status: 302,
                headers: vec![HttpHeader::new("Location", format!("/r{index}"))],
                ..FakeStep::default()
            });
        }
        let mut client = HttpClient::new(&mut transport, fast_settings());
        let error = client
            .get("https://api.test/start", HttpOptions::default())
            .expect_err("цепочка длиннее лимита — ошибка, а не ответ 302");
        assert_eq!(error.status, 302);
        assert_eq!(transport.opened, 6);
    }

    #[test]
    fn client_drops_token_on_cross_host_redirect() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 302,
            headers: vec![HttpHeader::new("Location", "https://cdn.test/file")],
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep::default());
        let options = HttpOptions {
            headers: vec![HttpHeader::new("Authorization", "OAuth secret")],
            ..HttpOptions::default()
        };
        let mut client = HttpClient::new(&mut transport, fast_settings());
        client
            .get("https://api.test/stream", options)
            .expect("редирект пройден");
        assert!(header_has(&transport.requests[0].headers, "Authorization"));
        assert!(!header_has(&transport.requests[1].headers, "Authorization"));
    }

    #[test]
    fn client_post_redirect_drops_form() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 303,
            headers: vec![HttpHeader::new("Location", "/done")],
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep::default());
        let options = HttpOptions {
            form: vec![QueryParam::new("code", "x")],
            ..HttpOptions::default()
        };
        let mut client = HttpClient::new(&mut transport, fast_settings());
        client
            .post("https://api.test/token", "", options)
            .expect("редирект пройден");
        assert_eq!(transport.requests[0].body, "code=x");
        assert!(transport.requests[1].body.is_empty());
        assert!(!header_has(&transport.requests[1].headers, "Content-Type"));
    }

    #[test]
    fn client_honours_retry_after() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 429,
            headers: vec![HttpHeader::new("Retry-After", "7")],
            ..FakeStep::default()
        });
        transport.steps.push(FakeStep::default());
        let delays = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&delays);
        let settings = HttpSettings {
            wait_before_retry: Some(Box::new(move |delay| sink.borrow_mut().push(delay))),
            ..fast_settings()
        };
        let mut client = HttpClient::new(&mut transport, settings);
        client
            .get("https://api.test/x", HttpOptions::default())
            .expect("повтор после паузы");
        assert_eq!(*delays.borrow(), vec![7_000]);
    }

    #[test]
    fn client_gives_up_when_pause_exceeds_budget() {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            status: 503,
            headers: vec![HttpHeader::new("Retry-After", "30")],
            ..FakeStep::default()
        });
        let settings = HttpSettings {
            request_budget_ms: 5_000,
            ..fast_settings()
        };
        let mut client = HttpClient::new(&mut transport, settings);
        let error = client
            .get("https://api.test/x", HttpOptions::default())
            .expect_err("пауза длиннее бюджета");
        assert_eq!(error.kind, HttpErrorKind::ServerError);
        assert_eq!(error.retry_after_ms, Some(30_000));
        assert_eq!(transport.opened, 1);
    }

    fn broken_then(second: FakeStep) -> FakeTransport {
        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            headers: vec![HttpHeader::new("Content-Length", "10")],
            body: b"hello".to_vec(),
            read_fail: Some(TransportError::new(HttpErrorKind::ConnectionLost, "обрыв")),
            ..FakeStep::default()
        });
        transport.steps.push(second);
        transport
    }

    #[test]
    fn download_resumes_after_drop() {
        let directory = scratch("resume");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("папка теста создаётся");
        let target = directory.join("track.mp3");

        let mut transport = broken_then(FakeStep {
            status: 206,
            headers: vec![
                HttpHeader::new("Content-Range", "bytes 5-9/10"),
                HttpHeader::new("Content-Length", "5"),
            ],
            body: b"world".to_vec(),
            ..FakeStep::default()
        });
        let mut client = HttpClient::new(&mut transport, fast_settings());
        let response = client
            .download(
                "https://cdn.test/track.mp3",
                &target,
                HttpOptions::default(),
            )
            .expect("файл докачан");
        assert_eq!(response.status, 206);
        assert_eq!(
            std::fs::read(&target).expect("файл читается"),
            b"helloworld"
        );
        assert!(!header_has(&transport.requests[0].headers, "Range"));
        assert_eq!(
            header_value(&transport.requests[1].headers, "Range"),
            Some("bytes=5-")
        );
        assert_eq!(
            header_value(&transport.requests[1].headers, "Accept-Encoding"),
            Some("identity")
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn download_restarts_when_server_ignores_range() {
        let directory = scratch("restart");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("папка теста создаётся");
        let target = directory.join("track.mp3");

        let mut transport = broken_then(FakeStep {
            body: b"helloworld".to_vec(),
            ..FakeStep::default()
        });
        let mut client = HttpClient::new(&mut transport, fast_settings());
        client
            .download(
                "https://cdn.test/track.mp3",
                &target,
                HttpOptions::default(),
            )
            .expect("файл скачан заново");
        assert_eq!(
            std::fs::read(&target).expect("файл читается"),
            b"helloworld"
        );

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn download_ignores_memory_limit() {
        let directory = scratch("big");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("папка теста создаётся");
        let target = directory.join("track.mp3");

        let mut transport = FakeTransport::default();
        transport.steps.push(FakeStep {
            body: vec![b'x'; 1_000],
            ..FakeStep::default()
        });
        let settings = HttpSettings {
            max_body_bytes: 100,
            ..fast_settings()
        };
        let mut client = HttpClient::new(&mut transport, settings);
        client
            .download(
                "https://cdn.test/track.mp3",
                &target,
                HttpOptions::default(),
            )
            .expect("лимит памяти на файл не действует");
        assert_eq!(std::fs::metadata(&target).expect("файл есть").len(), 1_000);

        let _ = std::fs::remove_dir_all(&directory);
    }
}
