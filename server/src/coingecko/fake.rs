//! Test-only CoinGecko upstream: scripted replies per path, hit counts, and the key header seen.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct Reply {
    status: u16,
    body: Value,
    retry_after: Option<u64>,
}

impl Reply {
    pub fn ok(body: Value) -> Self {
        Self::status(200, body)
    }

    pub fn fixture(name: &str) -> Self {
        Self::ok(super::dto::tests::fixture(name))
    }

    pub fn status(status: u16, body: Value) -> Self {
        Self {
            status,
            body,
            retry_after: None,
        }
    }

    pub fn error_code(status: u16, code: u32) -> Self {
        Self::status(status, json!({ "status": { "error_code": code } }))
    }

    pub fn retry_after(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs);
        self
    }
}

#[derive(Default)]
struct Upstream {
    /// Replies queued per path; the last one repeats.
    replies: Mutex<HashMap<String, VecDeque<Reply>>>,
    hits: Mutex<HashMap<String, usize>>,
    keys: Mutex<Vec<String>>,
    uris: Mutex<Vec<String>>,
}

pub struct Fake {
    pub url: String,
    upstream: Arc<Upstream>,
}

impl Fake {
    pub async fn start() -> Self {
        let upstream = Arc::new(Upstream::default());
        let app = Router::new().fallback(respond).with_state(upstream.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { url, upstream }
    }

    pub fn reply(&self, path: &str, replies: impl IntoIterator<Item = Reply>) {
        self.upstream
            .replies
            .lock()
            .unwrap()
            .insert(path.into(), replies.into_iter().collect());
    }

    pub fn hits(&self, path: &str) -> usize {
        self.upstream
            .hits
            .lock()
            .unwrap()
            .get(path)
            .copied()
            .unwrap_or(0)
    }

    /// `x-cg-pro-api-key` of every request, in order.
    pub fn keys(&self) -> Vec<String> {
        self.upstream.keys.lock().unwrap().clone()
    }

    /// Path and query of every request, in order.
    pub fn uris(&self) -> Vec<String> {
        self.upstream.uris.lock().unwrap().clone()
    }
}

async fn respond(
    State(upstream): State<Arc<Upstream>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path().to_owned();
    *upstream
        .hits
        .lock()
        .unwrap()
        .entry(path.clone())
        .or_default() += 1;
    upstream.uris.lock().unwrap().push(uri.to_string());
    if let Some(key) = headers.get("x-cg-pro-api-key") {
        let key = String::from_utf8_lossy(key.as_bytes()).into_owned();
        upstream.keys.lock().unwrap().push(key);
    }
    let reply = next_reply(&upstream, &path);
    let status = StatusCode::from_u16(reply.status).unwrap();
    let mut response = (status, axum::Json(reply.body)).into_response();
    if let Some(secs) = reply.retry_after {
        response
            .headers_mut()
            .insert("retry-after", secs.to_string().parse().unwrap());
    }
    response
}

fn next_reply(upstream: &Upstream, path: &str) -> Reply {
    let mut replies = upstream.replies.lock().unwrap();
    let Some(queue) = replies.get_mut(path) else {
        return Reply::status(404, json!({ "error": "no fake reply" }));
    };
    if queue.len() > 1 {
        queue.pop_front().unwrap()
    } else {
        queue.front().cloned().unwrap()
    }
}
