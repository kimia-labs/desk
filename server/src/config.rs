//! Settings from environment variables (12-factor; see `.env.example`).

use std::net::SocketAddr;

const DEFAULT_BIND: &str = "0.0.0.0:8080";
const DEFAULT_RPC: &str = "https://api.mainnet-beta.solana.com";
const DEFAULT_MAX_SESSIONS: usize = 5_000;
const DEFAULT_MAX_SESSIONS_PER_IP: usize = 20;

#[derive(Debug, Clone)]
pub struct Config {
    /// `BIND_ADDR`.
    pub bind: SocketAddr,
    /// `DATABASE_URL`. None = no candle history (REST candles go straight to the venue).
    pub database_url: Option<String>,
    /// `SOLANA_RPC_URL` (Helius). Secret: it carries the key.
    pub rpc_url: String,
    /// `JUPITER_API_KEY`: raises the Jupiter Predict request budget.
    pub jupiter_api_key: Option<String>,
    /// `PACIFICA_API_KEY`: raises Pacifica rate limits (not auth).
    pub pacifica_api_key: Option<String>,
    /// `CORS_ORIGINS`, comma separated. Empty = no browser origin allowed.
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
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let bind = get("BIND_ADDR").unwrap_or_else(|| DEFAULT_BIND.into());
        let count = |key: &str, default: usize| match get(key) {
            Some(v) => v
                .parse::<usize>()
                .map_err(|_| format!("{key}: not a number: {v}")),
            None => Ok(default),
        };
        let max_sessions = count("MAX_SESSIONS", DEFAULT_MAX_SESSIONS)?;
        let max_sessions_per_ip = count("MAX_SESSIONS_PER_IP", DEFAULT_MAX_SESSIONS_PER_IP)?;
        Ok(Self {
            bind: bind
                .parse()
                .map_err(|_| format!("BIND_ADDR: bad address: {bind}"))?,
            database_url: get("DATABASE_URL"),
            rpc_url: get("SOLANA_RPC_URL").unwrap_or_else(|| DEFAULT_RPC.into()),
            jupiter_api_key: get("JUPITER_API_KEY"),
            pacifica_api_key: get("PACIFICA_API_KEY"),
            cors_origins: get("CORS_ORIGINS")
                .map(|v| {
                    v.split(',')
                        .map(|o| o.trim().to_owned())
                        .filter(|o| !o.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            max_sessions,
            max_sessions_per_ip,
            trust_proxy: get("TRUST_PROXY").is_some_and(|v| v == "1"),
            log_json: get("LOG_FORMAT").is_some_and(|v| v == "json"),
        })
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
        assert_eq!(c.bind.to_string(), DEFAULT_BIND);
        assert_eq!(c.rpc_url, DEFAULT_RPC);
        assert!(c.database_url.is_none() && c.jupiter_api_key.is_none());
        assert!(c.cors_origins.is_empty() && !c.log_json);
        assert_eq!(c.max_sessions, DEFAULT_MAX_SESSIONS);
        assert_eq!(c.max_sessions_per_ip, DEFAULT_MAX_SESSIONS_PER_IP);
        assert!(!c.trust_proxy);
    }

    #[test]
    fn reads_and_trims_values() {
        let c = cfg(&[
            ("BIND_ADDR", "127.0.0.1:9000"),
            ("JUPITER_API_KEY", "  k  "),
            ("PACIFICA_API_KEY", " "),
            ("CORS_ORIGINS", "tauri://localhost, http://localhost:1420,"),
            ("LOG_FORMAT", "json"),
        ])
        .unwrap();
        assert_eq!(c.bind.port(), 9000);
        assert_eq!(c.jupiter_api_key.as_deref(), Some("k"));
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
