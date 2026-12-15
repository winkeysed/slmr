//! Настройки сети: прокси, таймауты, повторы и кэш. Значения переживают
//! перезапуск, а применяет их сетевой слой — здесь только разбор и запись.
//!
//! Порт `src/core/net_config.h`. Таймауты и лимиты прижимаются при чтении:
//! нулевой таймаут в файле означал бы «висеть вечно».

use serde_json::Value;

use crate::json::{get_int, get_string_or, number, object, section, text};

/// Всё, что касается сети и переживает перезапуск. Пустой прокси — напрямую.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetConfig {
    pub proxy: String,
    /// Адреса мимо прокси: `127.0.0.1;localhost`.
    pub proxy_bypass: String,
    pub connect_timeout_ms: i64,
    pub receive_timeout_ms: i64,
    /// Общий бюджет запроса; 0 — без ограничения.
    pub request_budget_ms: i64,
    /// Повторов после первой попытки.
    pub retries: i32,
    pub user_agent: String,
    /// Пусто — папка кэша по умолчанию.
    pub cache_dir: String,
    /// 0 — без лимита.
    pub cache_limit_mb: i64,
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            proxy: String::new(),
            proxy_bypass: String::new(),
            connect_timeout_ms: 15_000,
            receive_timeout_ms: 30_000,
            request_budget_ms: 120_000,
            retries: 3,
            user_agent: "SLMM/1.0".to_owned(),
            cache_dir: String::new(),
            cache_limit_mb: 0,
        }
    }
}

/// Читает секцию `net`. Отсутствующая или битая секция — значения по умолчанию.
pub(crate) fn read_net_config(root: &Value) -> NetConfig {
    let defaults = NetConfig::default();
    let Some(section) = section(root, "net") else {
        return defaults;
    };

    NetConfig {
        proxy: get_string_or(section, "proxy", &defaults.proxy),
        proxy_bypass: get_string_or(section, "proxyBypass", &defaults.proxy_bypass),
        connect_timeout_ms: get_int(section, "connectTimeoutMs", defaults.connect_timeout_ms)
            .clamp(1_000, 300_000),
        receive_timeout_ms: get_int(section, "receiveTimeoutMs", defaults.receive_timeout_ms)
            .clamp(1_000, 300_000),
        request_budget_ms: get_int(section, "requestBudgetMs", defaults.request_budget_ms)
            .clamp(0, 600_000),
        retries: get_int(section, "retries", i64::from(defaults.retries)).clamp(0, 10) as i32,
        user_agent: get_string_or(section, "userAgent", &defaults.user_agent),
        cache_dir: get_string_or(section, "cacheDir", &defaults.cache_dir),
        cache_limit_mb: get_int(section, "cacheLimitMb", defaults.cache_limit_mb).max(0),
    }
}

/// Пишет секцию `net` в файл настроек.
pub(crate) fn write_net_config(net: &NetConfig) -> Value {
    object([
        ("proxy", text(&net.proxy)),
        ("proxyBypass", text(&net.proxy_bypass)),
        ("connectTimeoutMs", number(net.connect_timeout_ms)),
        ("receiveTimeoutMs", number(net.receive_timeout_ms)),
        ("requestBudgetMs", number(net.request_budget_ms)),
        ("retries", number(i64::from(net.retries))),
        ("userAgent", text(&net.user_agent)),
        ("cacheDir", text(&net.cache_dir)),
        ("cacheLimitMb", number(net.cache_limit_mb)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_section_keeps_defaults() {
        let net = read_net_config(&json!({ "volume": 300 }));
        assert_eq!(net, NetConfig::default());
    }

    #[test]
    fn clamps_unusable_values() {
        let net = read_net_config(&json!({
            "net": {
                "connectTimeoutMs": 5,
                "receiveTimeoutMs": 900_000,
                "requestBudgetMs": -1,
                "retries": 99,
                "cacheLimitMb": -8,
            }
        }));
        assert_eq!(net.connect_timeout_ms, 1_000);
        assert_eq!(net.receive_timeout_ms, 300_000);
        assert_eq!(net.request_budget_ms, 0);
        assert_eq!(net.retries, 10);
        assert_eq!(net.cache_limit_mb, 0);
    }

    #[test]
    fn writes_and_reads_back() {
        let net = NetConfig {
            proxy: "socks5://127.0.0.1:1080".to_owned(),
            proxy_bypass: "localhost".to_owned(),
            retries: 0,
            cache_limit_mb: 512,
            ..NetConfig::default()
        };
        let written = write_net_config(&net);
        let root = json!({ "net": written });
        assert_eq!(read_net_config(&root), net);
    }
}
