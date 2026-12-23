//! The trader's own Solana RPC address. It may hold a key: it stays in this process and in a file
//! only the user can read, and is never logged, put in an error or sent to the window in full.

use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use desk_model::{Error, Result};
use reqwest::Url;
use serde_json::{Value, json};

use crate::app::App;
use crate::dto::OwnRpc;
use crate::files;

const FILE: &str = "rpc.json";
const MAINNET_GENESIS: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
const TEST_TIMEOUT: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// Failed checks in a row before the user is told.
const FAILS: u32 = 3;

static URL: RwLock<Option<String>> = RwLock::new(None);

fn reject(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "rpc_address".into(),
        message: message.into(),
    }
}

/// None: Desk's own.
pub fn url() -> Option<String> {
    URL.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// At launch, before anything asks for an RPC. Returns what to tell the user.
pub fn load(dir: &Path) -> Option<String> {
    let saved = files::load::<String>(&dir.join(FILE), "Solana RPC address");
    let url = saved.value.filter(|u| parse(u).is_ok());
    *URL.write().unwrap_or_else(|e| e.into_inner()) = url;
    (saved.problem).map(|_| {
        "Your saved Solana RPC address could not be read. Check it in Settings, Advanced".into()
    })
}

/// https anywhere, http only on this Mac.
fn parse(raw: &str) -> Result<Url> {
    let url = Url::parse(raw.trim()).map_err(|_| reject("that is not a web address"))?;
    let is_local = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
    );
    match url.scheme() {
        "https" => Ok(url),
        "http" if is_local => Ok(url),
        _ => Err(reject(
            "the address must start with https:// (http only for localhost)",
        )),
    }
}

/// "rpc.example.com/••••": the host alone, the rest may be a key.
fn masked(url: &str) -> Option<String> {
    let u = parse(url).ok()?;
    let port = u.port().map_or(String::new(), |p| format!(":{p}"));
    let has_more = u.path() != "/" || u.query().is_some() || !u.username().is_empty();
    let rest = if has_more { "/••••" } else { "" };
    Some(format!("{}{port}{rest}", u.host_str()?))
}

pub fn status() -> OwnRpc {
    OwnRpc {
        address: url().as_deref().and_then(masked),
    }
}

/// Answers, and for Solana mainnet.
async fn test(url: &Url) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(TEST_TIMEOUT)
        // a redirect would carry the requests to an address nobody checked
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| reject("no web client"))?;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "getGenesisHash"});
    let no_answer = |e: reqwest::Error| {
        reject(match e.is_timeout() {
            true => "it did not answer in 10 seconds",
            false => "it could not be reached",
        })
    };
    let r = client
        .post(url.clone())
        .json(&body)
        .send()
        .await
        .map_err(no_answer)?;
    let status = r.status().as_u16();
    if matches!(status, 401 | 403) {
        return Err(reject("it refused the key in the address"));
    }
    if !(200..300).contains(&status) {
        return Err(reject(format!("it answered with error {status}")));
    }
    let v: Value = (r.json().await).map_err(|_| reject("it is not a Solana RPC"))?;
    match v["result"].as_str() {
        Some(MAINNET_GENESIS) => Ok(()),
        Some(_) => Err(reject(
            "it is not Solana mainnet, but devnet, testnet or a local chain",
        )),
        None => Err(reject("it is not a Solana RPC")),
    }
}

fn switch(app: &App, url: Option<String>) {
    *URL.write().unwrap_or_else(|e| e.into_inner()) = url;
    app.rpc_changed(&crate::rpc_url());
}

/// Tested first; the old one stays when the new one fails.
pub async fn set(app: &App, raw: &str) -> Result<OwnRpc> {
    let url = parse(raw)?;
    test(&url).await?;
    files::save(&app.data_dir().join(FILE), url.as_str())
        .map_err(|e| Error::Other(format!("RPC address not saved: {e}")))?;
    switch(app, Some(url.into()));
    Ok(status())
}

pub fn reset(app: &App) -> Result<OwnRpc> {
    files::remove(&app.data_dir().join(FILE))
        .map_err(|e| Error::Other(format!("RPC address not removed: {e}")))?;
    switch(app, None);
    Ok(status())
}

/// Tells the user once when their own RPC stops working; Desk never switches by itself.
pub async fn watch(app: Arc<App>) {
    let (mut fails, mut of) = (0, None);
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        let now = url();
        if now != of {
            (fails, of) = (0, now);
        }
        let Some(url) = of.as_deref().and_then(|u| parse(u).ok()) else {
            continue;
        };
        match test(&url).await {
            Ok(()) => fails = 0,
            Err(e) => {
                fails += 1;
                if fails == FAILS {
                    app.notice(failing(&e));
                }
            }
        }
    }
}

fn failing(e: &Error) -> String {
    let why = match e {
        Error::Rejected { message, .. } => message.as_str(),
        _ => "it does not answer",
    };
    format!(
        "Your own Solana RPC has a problem: {why}. Swaps, Phoenix and predictions may not work. \
         Fix it or go back to Desk's RPC in Settings, Advanced"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spot::tests_rpc::serve;

    #[test]
    fn only_https_or_this_mac() {
        for ok in [
            "https://rpc.example.com/?api-key=K",
            " https://a.b/c ",
            "http://localhost:8899",
            "http://127.0.0.1:8899",
        ] {
            assert!(parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://rpc.example.com",
            "http://localhost.evil.com",
            "ws://localhost",
            "file:///etc/passwd",
            "rpc.example.com",
            "",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_key_is_never_shown() {
        for (url, shown) in [
            (
                "https://rpc.example.com/?api-key=SECRET",
                "rpc.example.com/••••",
            ),
            ("https://x.quiknode.pro/SECRET/", "x.quiknode.pro/••••"),
            (
                "https://SECRET:SECRET@rpc.example.com",
                "rpc.example.com/••••",
            ),
            ("http://localhost:8899", "localhost:8899"),
        ] {
            assert_eq!(masked(url).unwrap(), shown);
        }
    }

    #[tokio::test]
    async fn only_a_mainnet_node_passes_and_no_error_holds_the_address() {
        let run = async |answer: Value| {
            let (url, _) = serve(move |_| answer.clone());
            test(&Url::parse(&format!("{url}/SECRET")).unwrap()).await
        };
        run(json!({ "result": MAINNET_GENESIS })).await.unwrap();
        let devnet = run(json!({"result": "EtWTRABZaYq6iMfeYKouRu166VU2xqa1"})).await;
        let down = test(&Url::parse("http://127.0.0.1:9/SECRET").unwrap()).await;
        for (r, want) in [
            (devnet, "mainnet"),
            (run(json!({})).await, "not a Solana RPC"),
            (down, "reached"),
        ] {
            let e = r.unwrap_err();
            assert!(e.to_string().contains(want), "{e}");
            assert!(!format!("{e} {e:?} {}", failing(&e)).contains("SECRET"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_address_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("desk-rpc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        files::save(&dir.join(FILE), "https://a/SECRET").unwrap();
        let mode = std::fs::metadata(dir.join(FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
