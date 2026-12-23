//! Settings from environment variables (12-factor; see `.env.example`).

use std::fmt;
use std::net::SocketAddr;
use std::str::FromStr;

const DEFAULT_BIND: &str = "127.0.0.1:8080";
const DEFAULT_RPC: &str = "https://api.mainnet-beta.solana.com";
const DEFAULT_MAX_SESSIONS: usize = 5_000;
const DEFAULT_MAX_SESSIONS_PER_IP: usize = 20;
const DEFAULT_CORS_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "http://localhost:1420",
];
const DEFAULT_CG_BASE_URL: &str = "https://pro-api.coingecko.com/api/v3";
const DEFAULT_CG_WS_URL: &str = "wss://stream.coingecko.com/v1";
/// 90% of the plan's 500 rpm.
const DEFAULT_CG_RPM: u32 = 450;
const DEFAULT_CG_DAILY_CREDITS: u32 = 20_000;
const DEFAULT_CG_FUNDING_EXCHANGES: &[&str] = &[
    "pacifica",
    "phoenix",
    "binance_futures",
    "bybit",
    "okex_swap",
    "hyperliquid",
    "gmx-perpetuals-v2-solana",
];

/// A credential that never prints: `Debug` shows `Secret(***)`, and there is no `Display` or
/// `Serialize`.
#[derive(Clone)]
pub struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl Secret {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// `BIND_ADDR`.
    pub bind: SocketAddr,
    /// `DATABASE_URL`. None = no candle history (REST candles go straight to the venue).
    pub database_url: Option<String>,
    /// `SOLANA_RPC_URL` (Helius). Secret: it carries the key.
    pub rpc_url: String,
    /// `PACIFICA_API_KEY`: raises Pacifica rate limits (not auth).
    pub pacifica_api_key: Option<String>,
    /// `CORS_ORIGINS`, comma separated. Unset = the desktop app's webview origins.
    pub cors_origins: Vec<String>,
    /// `MAX_SESSIONS`: concurrent WebSocket clients.
    pub max_sessions: usize,
    /// `MAX_SESSIONS_PER_IP`: concurrent WebSocket clients from one address.
    pub max_sessions_per_ip: usize,
    /// `TRUST_PROXY=1`: take the client address from `X-Forwarded-For` (set only behind the
    /// ALB, never when the port is reachable directly: clients could forge it).
    pub trust_proxy: bool,
    /// `LOG_FORMAT=json` for structured logs (CloudWatch); anything else = human readable.
    pub log_json: bool,
    /// `CG_API_KEY`. None = CoinGecko off.
    pub cg_api_key: Option<Secret>,
    /// `CG_BASE_URL`: CoinGecko REST root.
    pub cg_base_url: String,
    /// `CG_WS_URL`: CoinGecko stream socket.
    pub cg_ws_url: String,
    /// `CG_RPM`: requests per minute the CoinGecko limiter allows.
    pub cg_rpm: u32,
    /// `CG_DAILY_CREDITS`: upper bound on CoinGecko credits spent per UTC day.
    pub cg_daily_credits: u32,
    /// `CG_FUNDING_EXCHANGES`, comma separated: CoinGecko derivatives exchanges read for funding.
    pub cg_funding_exchanges: Vec<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub(crate) fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let text = |key: &str, default: &str| get(key).unwrap_or_else(|| default.into());
        let bind = text("BIND_ADDR", DEFAULT_BIND);
        Ok(Self {
            bind: bind
                .parse()
                .map_err(|_| format!("BIND_ADDR: bad address: {bind}"))?,
            database_url: get("DATABASE_URL"),
            rpc_url: text("SOLANA_RPC_URL", DEFAULT_RPC),
            pacifica_api_key: get("PACIFICA_API_KEY"),
            cors_origins: list_or(get("CORS_ORIGINS"), DEFAULT_CORS_ORIGINS),
            max_sessions: parse_or(get, "MAX_SESSIONS", DEFAULT_MAX_SESSIONS)?,
            max_sessions_per_ip: parse_or(get, "MAX_SESSIONS_PER_IP", DEFAULT_MAX_SESSIONS_PER_IP)?,
            trust_proxy: get("TRUST_PROXY").is_some_and(|v| v == "1"),
            log_json: get("LOG_FORMAT").is_some_and(|v| v == "json"),
            cg_api_key: get("CG_API_KEY").map(Secret),
            cg_base_url: text("CG_BASE_URL", DEFAULT_CG_BASE_URL),
            cg_ws_url: text("CG_WS_URL", DEFAULT_CG_WS_URL),
            cg_rpm: parse_or(get, "CG_RPM", DEFAULT_CG_RPM)?,
            cg_daily_credits: parse_or(get, "CG_DAILY_CREDITS", DEFAULT_CG_DAILY_CREDITS)?,
            cg_funding_exchanges: list_or(
                get("CG_FUNDING_EXCHANGES"),
                DEFAULT_CG_FUNDING_EXCHANGES,
            ),
        })
    }
}

/// True when the CoinGecko key is served on a non-loopback address with no proxy in front, so
/// anyone who can reach the port spends the key's credits.
pub fn exposed_without_proxy(cfg: &Config) -> bool {
    cfg.cg_api_key.is_some() && !cfg.bind.ip().is_loopback() && !cfg.trust_proxy
}

fn parse_or<T: FromStr>(
    get: impl Fn(&str) -> Option<String>,
    key: &str,
    default: T,
) -> Result<T, String> {
    match get(key) {
        Some(v) => v.parse().map_err(|_| format!("{key}: not a number: {v}")),
        None => Ok(default),
    }
}

fn list_or(value: Option<String>, default: &[&str]) -> Vec<String> {
    match value {
        Some(v) => v
            .split(',')
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect(),
        None => default.iter().map(|item| (*item).to_owned()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn cfg(vars: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn defaults_without_env() {
        let c = cfg(&[]).unwrap();
        assert_eq!(c.bind.to_string(), "127.0.0.1:8080");
        assert_eq!(c.rpc_url, DEFAULT_RPC);
        assert!(c.database_url.is_none() && c.pacifica_api_key.is_none());
        assert!(!c.log_json);
        assert_eq!(c.max_sessions, DEFAULT_MAX_SESSIONS);
        assert_eq!(c.max_sessions_per_ip, DEFAULT_MAX_SESSIONS_PER_IP);
        assert!(!c.trust_proxy);
        assert!(c.cg_api_key.is_none());
        assert_eq!(c.cg_rpm, 450);
        assert_eq!(c.cg_daily_credits, 20_000);
        assert_eq!(
            c.cg_funding_exchanges,
            [
                "pacifica",
                "phoenix",
                "binance_futures",
                "bybit",
                "okex_swap",
                "hyperliquid",
                "gmx-perpetuals-v2-solana",
            ]
        );
    }

    #[test]
    fn blank_cg_key_means_off() {
        assert!(cfg(&[("CG_API_KEY", "  ")]).unwrap().cg_api_key.is_none());
    }

    #[test]
    fn secret_debug_hides_value() {
        let printed = format!("{:?}", cfg(&[("CG_API_KEY", "sk-test-123")]).unwrap());
        assert!(printed.contains("Secret(***)"));
        assert!(!printed.contains("sk-test-123"), "key leaked");
    }

    #[test]
    fn reads_cg_settings() {
        let c = cfg(&[
            ("CG_RPM", "100"),
            ("CG_DAILY_CREDITS", "5000"),
            ("CG_BASE_URL", "http://127.0.0.1:9"),
            ("CG_WS_URL", "ws://127.0.0.1:9"),
            ("CG_FUNDING_EXCHANGES", " binance_futures , bybit,"),
        ])
        .unwrap();
        assert_eq!((c.cg_rpm, c.cg_daily_credits), (100, 5000));
        assert_eq!(c.cg_base_url, "http://127.0.0.1:9");
        assert_eq!(c.cg_ws_url, "ws://127.0.0.1:9");
        assert_eq!(c.cg_funding_exchanges, ["binance_futures", "bybit"]);
    }

    #[test]
    fn rejects_bad_cg_numbers() {
        assert!(cfg(&[("CG_RPM", "fast")]).is_err());
    }

    #[test]
    fn default_origins_cover_the_app() {
        assert_eq!(
            cfg(&[]).unwrap().cors_origins,
            [
                "tauri://localhost",
                "http://tauri.localhost",
                "http://localhost:1420"
            ]
        );
    }

    #[test]
    fn warns_when_exposed() {
        let exposed = |extra: &[(&str, &str)]| {
            let mut vars = vec![("CG_API_KEY", "k"), ("BIND_ADDR", "0.0.0.0:8080")];
            vars.extend_from_slice(extra);
            exposed_without_proxy(&cfg(&vars).unwrap())
        };
        assert!(exposed(&[]));
        assert!(!exposed(&[("BIND_ADDR", "127.0.0.1:8080")]));
        assert!(!exposed(&[("TRUST_PROXY", "1")]));
    }

    #[test]
    fn reads_and_trims_values() {
        let c = cfg(&[
            ("BIND_ADDR", "127.0.0.1:9000"),
            ("DATABASE_URL", "  postgres://x  "),
            ("PACIFICA_API_KEY", " "),
            ("CORS_ORIGINS", "tauri://localhost, http://localhost:1420,"),
            ("LOG_FORMAT", "json"),
        ])
        .unwrap();
        assert_eq!(c.bind.port(), 9000);
        assert_eq!(c.database_url.as_deref(), Some("postgres://x"));
        assert!(c.pacifica_api_key.is_none(), "blank = unset");
        assert_eq!(
            c.cors_origins,
            ["tauri://localhost", "http://localhost:1420"]
        );
        assert!(c.log_json);
    }

    #[test]
    fn rejects_bad_values() {
        assert!(cfg(&[("BIND_ADDR", "nope")]).is_err());
        assert!(cfg(&[("MAX_SESSIONS", "many")]).is_err());
        assert!(cfg(&[("MAX_SESSIONS_PER_IP", "-1")]).is_err());
    }
}
