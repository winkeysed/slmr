//! Диагностика сети для `slmr --net-check` и строки «Net check» на экране источников.
//!
//! Порт `app/net_check.*`. Вместо WinHTTP с запасным OpenSSL один транспорт на
//! `reqwest` + `rustls`: SOCKS5 теперь работает всегда, а версию TLS `reqwest` не
//! отдаёт, поэтому в отчёте вместо неё имя транспорта.

use std::time::{Duration, Instant};

use slmm_core::{NetConfig, ProxyMode, parse_proxy, proxy_label};
use slmm_net::{HttpClient, HttpOptions, HttpSettings, ReqwestTransport, TransportSettings};

const DEEZER_URL: &str = "https://api.deezer.com/track/3135556";
const IP_URL: &str = "https://api.ipify.org?format=json";
const CHECK_BUDGET_MS: u64 = 30_000;
pub const BACKEND_NAME: &str = "reqwest (rustls)";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetCheckEntry {
    pub ok: bool,
    /// HTTP-код; 0 — запрос не ушёл.
    pub status: u16,
    pub latency_ms: u64,
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetCheckResult {
    pub direct_deezer: NetCheckEntry,
    pub proxy_deezer: NetCheckEntry,
    pub external_ip: NetCheckEntry,
    pub proxy_configured: bool,
    pub proxy_label: String,
    pub external_ip_address: String,
    /// Чем шла проверка; пусто — запросы не ушли вовсе.
    pub backend: String,
}

/// Таймауты и агент транспорта из настроек. Общий код с воркером.
pub fn transport_settings(net: &NetConfig) -> TransportSettings {
    TransportSettings {
        connect_timeout: Duration::from_millis(net.connect_timeout_ms.max(0) as u64),
        read_timeout: Duration::from_millis(net.receive_timeout_ms.max(0) as u64),
        user_agent: net.user_agent.clone(),
    }
}

/// Политика клиента из настроек: бюджет и число повторов.
pub fn http_settings(net: &NetConfig) -> HttpSettings {
    HttpSettings {
        request_budget_ms: net.request_budget_ms.max(0) as u64,
        retries: net.retries.max(0) as u32,
        user_agent: net.user_agent.clone(),
        ..HttpSettings::default()
    }
}

/// Транспорт по настройкам. `use_proxy = false` — напрямую, мимо прокси.
pub fn make_transport(net: &NetConfig, use_proxy: bool) -> Result<ReqwestTransport, String> {
    let mut transport =
        ReqwestTransport::with_settings(transport_settings(net)).map_err(|error| error.message)?;
    if use_proxy {
        transport
            .set_proxy(&net.proxy)
            .map_err(|error| error.message)?;
        transport.set_proxy_bypass(&net.proxy_bypass);
    }
    Ok(transport)
}

/// Диагностика не ждёт четыре попытки на адрес: без повторов и с коротким бюджетом.
fn check_settings(net: &NetConfig) -> HttpSettings {
    let budget = match u64::try_from(net.request_budget_ms) {
        Ok(budget) if budget > 0 => budget.min(CHECK_BUDGET_MS),
        _ => CHECK_BUDGET_MS,
    };
    HttpSettings {
        request_budget_ms: budget,
        retries: 0,
        user_agent: net.user_agent.clone(),
        wait_before_retry: Some(Box::new(|_: u64| {})),
        ..HttpSettings::default()
    }
}

fn probe(transport: &mut ReqwestTransport, net: &NetConfig, url: &str) -> NetCheckEntry {
    let mut client = HttpClient::new(transport, check_settings(net));
    let started = Instant::now();
    let result = client.head(url, HttpOptions::default());
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    // но сеть при этом работает.
    match result {
        Ok(response) => NetCheckEntry {
            ok: true,
            status: response.status,
            latency_ms,
            error: String::new(),
        },
        Err(error) if error.status > 0 => NetCheckEntry {
            ok: true,
            status: error.status,
            latency_ms,
            error: String::new(),
        },
        Err(error) => NetCheckEntry {
            ok: false,
            status: 0,
            latency_ms,
            error: if error.message.is_empty() {
                "нет ответа".to_owned()
            } else {
                error.message
            },
        },
    }
}

fn failed(error: &str) -> NetCheckEntry {
    NetCheckEntry {
        error: error.to_owned(),
        ..NetCheckEntry::default()
    }
}

/// `{"ip":"1.2.3.4"}` → `1.2.3.4`. Ручной разбор: ради одного поля serde не нужен.
pub fn parse_ip(body: &str) -> Option<String> {
    let field = body.find("\"ip\"")?;
    let rest = &body[field + 4..];
    let rest = &rest[rest.find(':')? + 1..];
    let rest = &rest[rest.find('"')? + 1..];
    let value = &rest[..rest.find('"')?];
    (!value.is_empty()).then(|| value.to_owned())
}

fn annotate_proxy(entry: &mut NetCheckEntry, label: &str) {
    if entry.ok {
        return;
    }
    let text = if entry.error.is_empty() {
        "не отвечает"
    } else {
        entry.error.as_str()
    };
    entry.error = format!("{label}: {text}");
}

fn external_ip(transport: &mut ReqwestTransport, net: &NetConfig) -> (NetCheckEntry, String) {
    let mut client = HttpClient::new(transport, check_settings(net));
    match client.get(IP_URL, HttpOptions::default()) {
        Ok(response) => (
            NetCheckEntry {
                ok: true,
                status: response.status,
                ..NetCheckEntry::default()
            },
            parse_ip(&response.body).unwrap_or_default(),
        ),
        Err(error) => (failed(&error.message), String::new()),
    }
}

/// Ошибки отдельных адресов попадают в результат; `Err` — проверка не
/// запустилась вовсе (неверный прокси, нет сетевого рантайма).
pub fn run_net_check(net: &NetConfig) -> Result<NetCheckResult, String> {
    let spec =
        parse_proxy(&net.proxy).map_err(|error| format!("неверный адрес прокси: {error}"))?;
    let mut result = NetCheckResult {
        proxy_configured: spec.mode != ProxyMode::Direct,
        proxy_label: proxy_label(&spec),
        ..NetCheckResult::default()
    };

    let mut direct = make_transport(net, false)?;
    result.backend = BACKEND_NAME.to_owned();
    result.direct_deezer = probe(&mut direct, net, DEEZER_URL);

    if !result.proxy_configured {
        let (entry, address) = external_ip(&mut direct, net);
        result.external_ip = entry;
        result.external_ip_address = address;
        return Ok(result);
    }

    match make_transport(net, true) {
        Ok(mut proxied) => {
            result.proxy_deezer = probe(&mut proxied, net, DEEZER_URL);
            // Внешний IP смотрим тем же путём, которым пойдёт музыка.
            let (entry, address) = external_ip(&mut proxied, net);
            result.external_ip = entry;
            result.external_ip_address = address;
        }
        Err(error) => {
            result.proxy_deezer = failed(&error);
            result.external_ip = failed(&error);
        }
    }
    let label = result.proxy_label.clone();
    annotate_proxy(&mut result.proxy_deezer, &label);
    annotate_proxy(&mut result.external_ip, &label);
    Ok(result)
}

fn entry_line(host: &str, entry: &NetCheckEntry) -> String {
    if entry.ok {
        format!(
            "    {host} — ок ({} мс, HTTP {})",
            entry.latency_ms, entry.status
        )
    } else {
        let error = if entry.error.is_empty() {
            "нет ответа"
        } else {
            entry.error.as_str()
        };
        format!("    {host} — недоступно: {error}")
    }
}

/// Человеческий отчёт: напрямую / через прокси, задержка, внешний IP.
pub fn format_net_check(result: &NetCheckResult) -> String {
    let mut out = String::from("Проверка сети\n  напрямую:\n");
    out += &entry_line("api.deezer.com    ", &result.direct_deezer);
    out.push('\n');
    out.push('\n');

    if result.proxy_configured {
        out += &format!("  через {}:\n", result.proxy_label);
        out += &entry_line("api.deezer.com    ", &result.proxy_deezer);
        out.push('\n');
        out.push('\n');
    } else {
        out += "  прокси не настроен\n";
    }

    out += "  внешний IP: ";
    if result.external_ip.ok && !result.external_ip_address.is_empty() {
        out += &result.external_ip_address;
    } else if result.external_ip.error.is_empty() {
        out += "не определён";
    } else {
        out += &format!("не определён ({})", result.external_ip.error);
    }
    out.push('\n');
    if !result.backend.is_empty() {
        out += &format!("  транспорт: {}\n", result.backend);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_is_read_from_ipify_json() {
        assert_eq!(
            parse_ip(r#"{"ip":"203.0.113.7"}"#).as_deref(),
            Some("203.0.113.7")
        );
        assert_eq!(parse_ip(r#"{ "ip" : "::1" }"#).as_deref(), Some("::1"));
        assert_eq!(parse_ip(r#"{"ip":""}"#), None);
        assert_eq!(parse_ip("not json"), None);
    }

    #[test]
    fn bad_proxy_stops_the_check_before_any_request() {
        let net = NetConfig {
            proxy: "ftp://nowhere".to_owned(),
            ..NetConfig::default()
        };
        let error = run_net_check(&net).unwrap_err();
        assert!(error.starts_with("неверный адрес прокси"), "{error}");
    }

    #[test]
    fn report_lists_direct_proxy_ip_and_backend() {
        let ok = NetCheckEntry {
            ok: true,
            status: 200,
            latency_ms: 42,
            error: String::new(),
        };
        let result = NetCheckResult {
            direct_deezer: ok.clone(),
            proxy_deezer: failed("http 127.0.0.1:40000: не отвечает"),
            external_ip: ok,
            proxy_configured: true,
            proxy_label: "http 127.0.0.1:40000".to_owned(),
            external_ip_address: "203.0.113.7".to_owned(),
            backend: BACKEND_NAME.to_owned(),
        };
        let report = format_net_check(&result);
        assert!(report.contains("через http 127.0.0.1:40000:"), "{report}");
        assert!(
            report.contains("недоступно: http 127.0.0.1:40000: не отвечает"),
            "{report}"
        );
        assert!(report.contains("внешний IP: 203.0.113.7"), "{report}");
        assert!(
            report.ends_with("транспорт: reqwest (rustls)\n"),
            "{report}"
        );
    }

    #[test]
    fn report_without_proxy_says_so() {
        let report = format_net_check(&NetCheckResult::default());
        assert!(report.contains("прокси не настроен"), "{report}");
        assert!(report.contains("внешний IP: не определён\n"), "{report}");
    }
}
