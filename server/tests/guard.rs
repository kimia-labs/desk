//! The request guard and CORS preflight on a real server.

use desk_server::{Config, History, Server};
use reqwest::{Method, RequestBuilder, StatusCode};

const CLIENT: &str = "x-desk-client";

async fn status(req: RequestBuilder) -> StatusCode {
    req.send().await.unwrap().status()
}

#[tokio::test]
async fn guard_and_preflight() {
    let cfg = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        database_url: None,
        rpc_url: String::new(),
        pacifica_api_key: None,
        cors_origins: vec!["tauri://localhost".into()],
        max_sessions: 2,
        max_sessions_per_ip: 2,
        trust_proxy: false,
        log_json: false,
        cg_api_key: None,
        cg_base_url: String::new(),
        cg_ws_url: String::new(),
        cg_rpm: 0,
        cg_daily_credits: 0,
        cg_funding_exchanges: vec![],
    };
    let server = Server::start(vec![], History::disabled(), &cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, server.app()).await });
    let client = reqwest::Client::new();
    let search = format!("{url}/v1/cg/search?q=bonk");

    assert_eq!(status(client.get(&search)).await, 403);
    let foreign = client
        .get(format!("{url}/health"))
        .header("origin", "https://evil.com");
    assert_eq!(status(foreign).await, 403);
    let ok = client.get(&search).header(CLIENT, "desk");
    assert_eq!(status(ok).await, 503, "past the guard; CoinGecko off");

    let preflight = client
        .request(Method::OPTIONS, &search)
        .header("origin", "tauri://localhost")
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", CLIENT)
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 200);
    let allowed = preflight.headers()["access-control-allow-headers"]
        .to_str()
        .unwrap();
    assert!(allowed.contains(CLIENT), "{allowed}");
}
