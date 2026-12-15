//! Подставной транспорт для тестов источников: ответ выбирается по самому
//! длинному совпавшему префиксу адреса. Нет маршрута — 404.

use slmm_net::{
    HttpClient, HttpHeader, HttpRequest, HttpSettings, Transport, TransportError, header_value,
};

struct Route {
    prefix: String,
    status: u16,
    headers: Vec<HttpHeader>,
    body: Vec<u8>,
}

#[derive(Default)]
pub struct MockTransport {
    routes: Vec<Route>,
    /// Адреса всех запросов по порядку.
    pub requests: Vec<String>,
    status: u16,
    headers: Vec<HttpHeader>,
    body: Vec<u8>,
    offset: usize,
}

impl MockTransport {
    pub fn route(mut self, prefix: &str, status: u16, body: impl Into<Vec<u8>>) -> Self {
        self.routes.push(Route {
            prefix: prefix.to_owned(),
            status,
            headers: Vec::new(),
            body: body.into(),
        });
        self
    }

    pub fn route_with_header(mut self, prefix: &str, status: u16, header: HttpHeader) -> Self {
        self.routes.push(Route {
            prefix: prefix.to_owned(),
            status,
            headers: vec![header],
            body: Vec::new(),
        });
        self
    }
}

/// Клиент без повторов: тестам источников паузы не нужны.
pub fn client(transport: &mut MockTransport) -> HttpClient<'_> {
    let settings = HttpSettings {
        retries: 0,
        ..HttpSettings::default()
    };
    HttpClient::new(transport, settings)
}

impl Transport for MockTransport {
    fn open(&mut self, request: &HttpRequest) -> Result<(), TransportError> {
        self.requests.push(request.url.clone());
        let route = self
            .routes
            .iter()
            .filter(|route| request.url.starts_with(&route.prefix))
            .max_by_key(|route| route.prefix.len());
        (self.status, self.headers, self.body) = match route {
            Some(route) => (route.status, route.headers.clone(), route.body.clone()),
            None => (404, Vec::new(), Vec::new()),
        };
        self.offset = 0;
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError> {
        let rest = &self.body[self.offset..];
        let count = rest.len().min(buffer.len());
        buffer[..count].copy_from_slice(&rest[..count]);
        self.offset += count;
        Ok(count)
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
