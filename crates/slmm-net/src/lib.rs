//! `slmm-net` — URL, политика HTTP (ретраи, редиректы, лимиты тела, таймауты)
//! и ошибки сети. Настоящий транспорт живёт только в реализации
//! `Transport`; тесты подставляют свои ответы без сети.
//!
//! Порт `src/net/*` и `src/platform/net_transport.*` — `reRust.md` §5.3.

#![forbid(unsafe_code)]

pub mod http;
pub mod transport;
pub mod url;

pub use http::{
    ContentRange, HttpClient, HttpError, HttpErrorKind, HttpHeader, HttpMethod, HttpOptions,
    HttpRequest, HttpResponse, HttpSettings, Transport, TransportError, error_kind_for_status,
    format_range_header, header_has, header_value, parse_content_range, parse_header_block,
};
pub use transport::{ReqwestTransport, TransportSettings};
pub use url::{
    QueryParam, Url, build_query, build_url, decode_form_value, default_port_for_scheme,
    encode_form_value, host_for_header, parse_query, parse_url, percent_decode, percent_encode,
    percent_encode_path, query_value, resolve_redirect,
};
