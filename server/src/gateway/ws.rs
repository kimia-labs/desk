//! One client stream. Reads the hub broadcast, keeps the events of its topics, and sends
//! them as one JSON array per `BATCH_EVERY` tick. A session that falls behind the broadcast
//! is resynced from snapshots instead of stalling.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{ConnectInfo, State as Ext};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use desk_wire::{BATCH_EVERY, Batch};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};

use super::State;
use super::ip::client_ip;
use super::protocol;
use crate::hub::{Hub, Topic};

/// Client messages are small subscription lists.
const MAX_CLIENT_MESSAGE: usize = 64 * 1024;
/// Server frames are split at this size.
const MAX_FRAME: usize = 256 * 1024;
const PING_EVERY: Duration = Duration::from_secs(20);
/// No frame (pong included) for this long: the client is gone.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// A client that can't take a frame in this long is dropped.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn upgrade(
    Ext(st): Ext<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let ip = client_ip(peer, &headers, st.trust_proxy);
    let Some(slot) = st.ips.take(ip) else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "too many streams from this address",
        )
            .into_response();
    };
    let Ok(permit) = st.sessions.clone().try_acquire_owned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many streams").into_response();
    };
    ws.max_message_size(MAX_CLIENT_MESSAGE)
        .on_upgrade(move |socket| async move {
            run(socket, st).await;
            drop((permit, slot));
        })
}

/// The topics a session holds; released on drop, so a panic or early return can't leak a
/// venue subscription.
struct Held {
    hub: Arc<Hub>,
    topics: HashSet<Topic>,
}

impl Held {
    fn replace(&mut self, new: HashSet<Topic>) -> Vec<desk_wire::StreamEvent> {
        let snaps = self.hub.retopic(&self.topics, &new);
        self.topics = new;
        snaps
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.hub.retopic(&self.topics, &HashSet::new());
    }
}

/// Why a session ended; decides the close frame.
enum End {
    Gone,
    Protocol(String),
    Shutdown,
}

async fn run(mut socket: WebSocket, st: Arc<State>) {
    let end = session(&mut socket, &st).await;
    let close = match end {
        End::Gone => None,
        End::Protocol(reason) => {
            tracing::warn!(%reason, "stream closed: client broke the protocol");
            Some((close_code::POLICY, reason))
        }
        End::Shutdown => Some((close_code::AWAY, "server restarting".into())),
    };
    if let Some((code, reason)) = close {
        let frame = CloseFrame {
            code,
            reason: reason.into(),
        };
        let _ = timeout(SEND_TIMEOUT, socket.send(Message::Close(Some(frame)))).await;
    }
}

async fn session(socket: &mut WebSocket, st: &State) -> End {
    let mut rx = st.hub.subscribe();
    let mut held = Held {
        hub: st.hub.clone(),
        topics: HashSet::new(),
    };
    let mut shutdown = st.shutdown.clone();
    let mut batch = Batch::default();
    st.hub
        .snapshot(&held.topics)
        .into_iter()
        .for_each(|e| batch.push(e));
    let mut flush = interval(BATCH_EVERY);
    flush.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut ping = interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_heard = Instant::now();

    loop {
        tokio::select! {
            msg = socket.recv() => {
                last_heard = Instant::now();
                match msg {
                    Some(Ok(Message::Text(text))) => match protocol::parse(&text, st.hub.venues()) {
                        Ok(topics) => held.replace(topics).into_iter().for_each(|e| batch.push(e)),
                        Err(reason) => return End::Protocol(reason),
                    },
                    Some(Ok(Message::Binary(_))) => return End::Protocol("text frames only".into()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return End::Gone,
                }
            }
            r = rx.recv() => match r {
                Ok(p) => {
                    if p.topic.as_ref().is_none_or(|t| held.topics.contains(t)) {
                        batch.push(p.event.clone());
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::debug!(missed, "stream lagged; resyncing from snapshots");
                    st.hub.snapshot(&held.topics).into_iter().for_each(|e| batch.push(e));
                }
                Err(RecvError::Closed) => return End::Shutdown,
            },
            _ = flush.tick() => {
                for frame in batch.drain_json(MAX_FRAME) {
                    match timeout(SEND_TIMEOUT, socket.send(Message::Text(frame.into()))).await {
                        Ok(Ok(())) => {}
                        _ => return End::Gone,
                    }
                }
            }
            _ = ping.tick() => {
                if last_heard.elapsed() > IDLE_TIMEOUT {
                    return End::Gone;
                }
                if timeout(SEND_TIMEOUT, socket.send(Message::Ping(Default::default()))).await.is_err() {
                    return End::Gone;
                }
            }
            _ = shutdown.changed() => return End::Shutdown,
        }
    }
}
