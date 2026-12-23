//! The page may talk to one desk-server only: the one saved in Settings, else the build's default.
//! Set in the content policy at launch, so a new address works after a restart.

use std::path::Path;

use tauri::utils::config::Csp;

/// Same variable as the UI's build default (docs/release.md).
const BUILD_DEFAULT: Option<&str> = option_env!("VITE_DESK_SERVER_URL");
const LOCAL_DEFAULT: &str = "http://localhost:8080";
/// Present in both policies; the server goes right after it.
const ANCHOR: &str = "http://ipc.localhost";

/// Adds the server to `csp` and `devCsp`. `store`: the UI's settings file.
pub fn allow_server(config: &mut tauri::Config, store: &Path) {
    let default = BUILD_DEFAULT
        .filter(|u| !u.is_empty())
        .unwrap_or(LOCAL_DEFAULT);
    let saved = std::fs::read(store).ok().and_then(|raw| saved_url(&raw));
    let Some(sources) = connect_sources(saved.as_deref().unwrap_or(default)) else {
        tracing::warn!("server address in Settings is not https; not allowed");
        return;
    };
    let security = &mut config.app.security;
    for csp in [&mut security.csp, &mut security.dev_csp] {
        if let Some(Csp::Policy(policy)) = csp {
            *policy = policy.replacen(ANCHOR, &format!("{ANCHOR} {sources}"), 1);
        }
    }
}

/// `settings` is zustand's JSON, kept as a string inside the store's JSON.
fn saved_url(raw: &[u8]) -> Option<String> {
    let store: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let settings: serde_json::Value = serde_json::from_str(store["settings"].as_str()?).ok()?;
    let url = settings["state"]["serverUrl"].as_str()?.trim();
    (!url.is_empty()).then(|| url.to_owned())
}

/// `https` + `wss` sources for `url`; plain `http` only for this Mac. Hosts with characters that
/// mean something in a policy (`;`, `*`, `'`) are refused.
fn connect_sources(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    let host = url.host_str()?;
    let ws = match url.scheme() {
        "https" => "wss",
        "http" if matches!(host, "localhost" | "127.0.0.1") => "ws",
        _ => return None,
    };
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
    {
        return None;
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!(
        "{}://{host}{port} {ws}://{host}{port}",
        url.scheme()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policies(config: &tauri::Config) -> [String; 2] {
        let s = &config.app.security;
        [&s.csp, &s.dev_csp].map(|c| c.as_ref().unwrap().to_string())
    }

    fn with_saved(url: &str) -> [String; 2] {
        // each call its own folder: tests run at the same time
        static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("desk-csp-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("desk.json");
        let settings = serde_json::json!({"state": {"serverUrl": url}, "version": 6}).to_string();
        std::fs::write(
            &store,
            serde_json::json!({ "settings": settings }).to_string(),
        )
        .unwrap();
        let mut config: tauri::Config =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        allow_server(&mut config, &store);
        policies(&config)
    }

    #[test]
    fn the_saved_server_is_the_only_one_allowed() {
        for policy in with_saved("https://desk.example.com/") {
            assert!(
                policy.contains(
                    "http://ipc.localhost https://desk.example.com wss://desk.example.com"
                ),
                "{policy}"
            );
            assert!(!policy.contains("8080"), "{policy}");
        }
        assert!(with_saved("")[0].contains("http://localhost:8080 ws://localhost:8080"));
        assert!(with_saved("https://a.example:8443")[0].contains("wss://a.example:8443"));
    }

    #[test]
    fn unsafe_addresses_are_left_out() {
        for url in [
            "http://desk.example.com",
            "https://a.com;script-src https://evil.com",
            "https://*",
            "https://*.example.com",
            "https://a';b",
            "file:///etc",
            "nonsense",
        ] {
            assert_eq!(connect_sources(url), None, "{url}");
        }
    }

    /// The policy the app ships with: scripts only from the app itself.
    #[test]
    fn scripts_stay_locked_to_the_app() {
        let [csp, _] = with_saved("https://desk.example.com");
        let scripts = csp.split("; ").find(|d| d.starts_with("script-src"));
        assert_eq!(scripts, Some("script-src 'self'"));
    }
}
