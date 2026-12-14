use std::process::ExitCode;

use desk_server::config::exposed_without_proxy;
use desk_server::{Config, History, Server};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    load_env_files();
    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("config: {e}");
            return ExitCode::FAILURE;
        }
    };
    init_tracing(cfg.log_json);
    if exposed_without_proxy(&cfg) {
        tracing::warn!(
            addr = %cfg.bind,
            "CoinGecko key served on a public address without TRUST_PROXY: anyone reaching this port spends its credits"
        );
    }

    let history = match History::connect(cfg.database_url.as_deref()).await {
        Ok(h) => h,
        Err(e) => {
            tracing::error!(error = %e, "database unavailable");
            return ExitCode::FAILURE;
        }
    };
    if !history.enabled() {
        tracing::warn!("DATABASE_URL not set: candle history off");
    }

    let server = Server::start(desk_server::venues(&cfg), history, &cfg);
    let listener = match tokio::net::TcpListener::bind(cfg.bind).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, addr = %cfg.bind, "bind failed");
            return ExitCode::FAILURE;
        }
    };
    tracing::info!(addr = %cfg.bind, "desk-server listening");

    let stop = server.stopper();
    let served = axum::serve(listener, server.app())
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            tracing::info!("shutting down");
            stop();
        })
        .await;
    if let Err(e) = server.history.flush().await {
        tracing::warn!(error = %e, "final candle flush failed");
    }
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "server error");
            ExitCode::FAILURE
        }
    }
}

/// `server/.env` when run from `main/`, `.env` when run from `server/`. dotenvy never overrides a
/// variable that is already set, so the real environment wins.
fn load_env_files() {
    for path in ["server/.env", ".env"] {
        let _ = dotenvy::from_path(path);
    }
}

fn init_tracing(json: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if json {
        builder.json().init();
    } else {
        builder.init();
    }
}

/// Ctrl-C locally; SIGTERM from Docker / ECS on deploy.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
}
