//! Request guard: DNS rebinding and cross-site calls must not spend the CoinGecko key.
//! Browsers can't forge `Host` or `Origin`, and a custom header forces a CORS preflight.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use desk_wire::{ErrorDto, ErrorKind};

use super::ApiError;

pub const CLIENT_HEADER: &str = "x-desk-client";
const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

pub struct Guard {
    pub origins: Vec<String>,
    /// Bound to loopback: only loopback `Host` names. Hosted deploys check `Host` at the proxy.
    pub loopback: bool,
}

pub async fn check(State(guard): State<Arc<Guard>>, req: Request, next: Next) -> Response {
    match guard.verdict(&req) {
        Ok(()) => next.run(req).await,
        Err(code) => forbidden(code).into_response(),
    }
}

impl Guard {
    fn verdict(&self, req: &Request) -> Result<(), &'static str> {
        let headers = req.headers();
        let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
        if self.loopback && !text(header::HOST).is_some_and(loopback_host) {
            return Err("bad_host");
        }
        if text(header::ORIGIN).is_some_and(|o| !self.origins.iter().any(|a| a == o)) {
            return Err("bad_origin");
        }
        if req.uri().path().starts_with("/v1/cg/") && !headers.contains_key(CLIENT_HEADER) {
            return Err("no_client");
        }
        Ok(())
    }
}

fn loopback_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.contains(']') => name,
        _ => host,
    };
    LOOPBACK_HOSTS.contains(&name)
}

fn forbidden(code: &str) -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        ErrorDto {
            kind: ErrorKind::Rejected,
            message: "request not allowed".into(),
            code: Some(code.into()),
            retry_after_ms: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(loopback: bool, headers: &[(&str, &str)], path: &str) -> Result<(), &'static str> {
        let guard = Guard {
            origins: vec!["tauri://localhost".into()],
            loopback,
        };
        let mut req = Request::builder().uri(path);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        guard.verdict(&req.body(axum::body::Body::empty()).unwrap())
    }

    #[test]
    fn host_must_be_loopback_when_bound_there() {
        for host in [
            "localhost:8080",
            "127.0.0.1:8080",
            "[::1]:8080",
            "localhost",
        ] {
            assert_eq!(
                verdict(true, &[("host", host)], "/health"),
                Ok(()),
                "{host}"
            );
        }
        for host in ["evil.com", "localhost.evil.com:8080", "[::1]evil"] {
            assert_eq!(verdict(true, &[("host", host)], "/health"), Err("bad_host"));
        }
        assert_eq!(verdict(true, &[], "/health"), Err("bad_host"));
        assert_eq!(
            verdict(false, &[("host", "desk.example")], "/health"),
            Ok(())
        );
    }

    #[test]
    fn origin_must_be_allowed_when_sent() {
        let host = ("host", "localhost:8080");
        let ok = [host, ("origin", "tauri://localhost")];
        assert_eq!(verdict(true, &ok, "/v1/markets"), Ok(()));
        let bad = [host, ("origin", "https://evil.com")];
        assert_eq!(verdict(true, &bad, "/v1/stream"), Err("bad_origin"));
    }

    #[test]
    fn coingecko_routes_need_client_header() {
        let host = ("host", "localhost:8080");
        assert_eq!(verdict(true, &[host], "/v1/cg/search"), Err("no_client"));
        let ok = [host, (CLIENT_HEADER, "desk")];
        assert_eq!(verdict(true, &ok, "/v1/cg/search"), Ok(()));
        assert_eq!(verdict(true, &[host], "/v1/markets"), Ok(()));
    }
}
