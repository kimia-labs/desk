//! Public market stream over one WebSocket. The account is re-read over REST: on every order or
//! fill message, and every few seconds for marks and margin.

use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use desk_model::{Event, Market, Result, Subscription, VenueAccount, VenueId, VenueStatus};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, interval, interval_at, sleep};
use tokio_tungstenite::tungstenite::Message;

use crate::{Hyperliquid, now_ms, parse};

/// The venue closes a connection it has sent nothing on for 60 s; a ping makes it answer.
const PING_EVERY: Duration = Duration::from_secs(25);
const STALE_AFTER: Duration = Duration::from_secs(15);
const DEAD_AFTER: Duration = Duration::from_secs(40);
/// About 26 of 1200 request weight each, plus 2 per builder exchange in use and 60 once a minute.
const ACCOUNT_EVERY: Duration = Duration::from_secs(5);
const ACCOUNT_RETRY: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1_500 });
/// Three reads in a row missed: what is on screen can't be trusted as live.
const ACCOUNT_STALE_AFTER: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 15_000 });
/// Order messages come in bursts; one read covers them.
const ACCOUNT_SETTLE: Duration = Duration::from_millis(400);
const HILO_MIN_GAP: Duration = Duration::from_secs(20);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

type Task<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

enum Exit {
    Done,
    Reconnect { healthy: bool },
}

pub(crate) async fn run(
    hl: &Hyperliquid,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) -> Result<()> {
    let mut wait = Duration::from_millis(500);
    loop {
        let Exit::Reconnect { healthy } = session(hl, &mut subs, &tx).await else {
            return Ok(());
        };
        if send_status(&tx, VenueStatus::Disconnected).await.is_err() {
            return Ok(());
        }
        if healthy {
            wait = Duration::from_millis(500);
        }
        tokio::select! {
            _ = sleep(wait) => {}
            _ = tx.closed() => return Ok(()),
            r = subs.changed() => if r.is_err() { return Ok(()) },
        }
        wait = (wait * 2).min(BACKOFF_MAX);
    }
}

async fn send_status(tx: &mpsc::Sender<Event>, status: VenueStatus) -> std::result::Result<(), ()> {
    let venue = VenueId::Hyperliquid;
    (tx.send(Event::Status { venue, status }).await).map_err(drop)
}

/// Wire subscriptions for what the app wants, as JSON strings so sets can be compared.
fn wanted(subs: &[Subscription], user: Option<&str>) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = subs
        .iter()
        .filter_map(|s| {
            Some(match s {
                Subscription::Ticker { symbol } => {
                    json!({"type": "activeAssetCtx", "coin": symbol})
                }
                Subscription::Book { symbol } => json!({"type": "l2Book", "coin": symbol}),
                Subscription::Trades { symbol } => json!({"type": "trades", "coin": symbol}),
                Subscription::Candles { symbol, interval } if interval != "1s" => {
                    json!({"type": "candle", "coin": symbol, "interval": interval})
                }
                Subscription::Candles { .. } | Subscription::Account { .. } => return None,
            })
        })
        .map(|v| v.to_string())
        .collect();
    let has_account = subs
        .iter()
        .any(|s| matches!(s, Subscription::Account { .. }));
    if let (Some(user), true) = (user, has_account) {
        for kind in ["orderUpdates", "userFills"] {
            out.insert(json!({"type": kind, "user": user}).to_string());
        }
        // one stream for the venue's own and every builder exchange
        out.insert(json!({"type": "twapStates", "user": user, "dex": "ALL_DEXS"}).to_string());
    }
    out
}

/// None: a message about the account, so it must be read again.
fn events(v: &Value) -> Option<Vec<Event>> {
    let d = &v["data"];
    let id = |coin: &Value| Some(Market::make_id(VenueId::Hyperliquid, coin.as_str()?));
    let event = match v["channel"].as_str().unwrap_or_default() {
        "orderUpdates" | "userFills" | "twapStates" => return None,
        "l2Book" => id(&d["coin"]).and_then(|market_id| {
            let book = parse::book(d).ok()?;
            Some(Event::Book { market_id, book })
        }),
        "activeAssetCtx" | "activeSpotAssetCtx" => (d["coin"].as_str())
            .and_then(|coin| parse::ticker(coin, &d["ctx"], now_ms()))
            .map(Event::Ticker),
        "trades" => id(&d[0]["coin"]).map(|market_id| {
            let mut trades: Vec<_> = (d.as_array().into_iter().flatten())
                .filter_map(parse::trade)
                .collect();
            trades.sort_by_key(|t| t.time);
            Event::Trades { market_id, trades }
        }),
        "candle" => id(&d["s"]).and_then(|market_id| {
            Some(Event::Candle {
                market_id,
                interval: d["i"].as_str()?.to_owned(),
                candle: parse::candle(d)?,
            })
        }),
        "error" => {
            tracing::warn!(message = %d, "hyperliquid ws: error");
            None
        }
        _ => None, // acks, pong
    };
    Some(event.into_iter().collect())
}

/// Keeps what an account message says itself.
fn note(hl: &Hyperliquid, user: &str, v: &Value) {
    let d = &v["data"];
    if v["channel"] == "twapStates" {
        return hl.set_twaps(Some(crate::twap::states(&d["states"])));
    }
    let rows = d.as_array().or(d["fills"].as_array()).into_iter().flatten();
    for r in rows {
        let coin = r["coin"].as_str().or(r["order"]["coin"].as_str());
        hl.note_coin(user, coin.unwrap_or_default());
    }
}

/// The TWAPs a stream told are only right while it is up.
struct Told<'a>(&'a Hyperliquid);

impl Drop for Told<'_> {
    fn drop(&mut self) {
        self.0.set_twaps(None);
    }
}

async fn session(
    hl: &Hyperliquid,
    subs: &mut watch::Receiver<Vec<Subscription>>,
    tx: &mpsc::Sender<Event>,
) -> Exit {
    let mut user_changes = hl.user.subscribe();
    let user = user_changes.borrow_and_update().clone();
    let url = format!("{}/ws", hl.url.replacen("http", "ws", 1));
    let ws = match tokio_tungstenite::connect_async(url).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            tracing::warn!(%e, "hyperliquid ws: connect failed");
            return Exit::Reconnect { healthy: false };
        }
    };
    let (mut w, mut r) = ws.split();
    let _told = Told(hl);
    if send_status(tx, VenueStatus::Ok).await.is_err() {
        return Exit::Done;
    }
    let mut sent: BTreeSet<String> = BTreeSet::new();
    let mut tickers: HashSet<String> = HashSet::new();
    let mut has_account = false;
    let mut changed = true;
    let mut got_any = false;
    let mut stale = false;
    let mut last_msg = Instant::now();
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    let mut check = interval(Duration::from_secs(1));
    let mut account_due = Instant::now();
    let mut account_at = Instant::now();
    let mut account: Option<Task<'_, Result<VenueAccount>>> = None;
    let mut hilo: Option<Task<'_, ()>> = None;
    let mut last_hilo: Option<Instant> = None;

    loop {
        if changed {
            changed = false;
            let desired = subs.borrow_and_update().clone();
            let has = |s: &Subscription| matches!(s, Subscription::Account { .. });
            if !std::mem::replace(&mut has_account, desired.iter().any(has)) {
                account_at = Instant::now();
            }
            tickers = desired
                .iter()
                .filter_map(|s| match s {
                    Subscription::Ticker { symbol } => Some(symbol.clone()),
                    _ => None,
                })
                .collect();
            let want = wanted(&desired, user.as_deref());
            let drops = sent.difference(&want).map(|s| ("unsubscribe", s));
            for (method, s) in drops.chain(want.difference(&sent).map(|s| ("subscribe", s))) {
                let m = format!(r#"{{"method":"{method}","subscription":{s}}}"#);
                if w.send(Message::text(m)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
            }
            sent = want;
            account_due = Instant::now();
        }
        tokio::select! {
            m = r.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    last_msg = Instant::now();
                    got_any = true;
                    let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                    let Some(list) = events(&v) else {
                        if let Some(user) = &user { note(hl, user, &v); }
                        account_due = account_due.min(Instant::now() + ACCOUNT_SETTLE);
                        continue;
                    };
                    for mut e in list {
                        if let Event::Ticker(t) = &mut e
                            && let Some((_, symbol)) = t.market_id.clone().split_once(':')
                        {
                            hl.hilo.fill(symbol, t);
                        }
                        if tx.send(e).await.is_err() { return Exit::Done; }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                    return Exit::Reconnect { healthy: got_any };
                }
                Some(Ok(_)) => last_msg = Instant::now(),
            },
            _ = ping.tick() => {
                if w.send(Message::text(r#"{"method":"ping"}"#)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
            }
            _ = check.tick() => {
                let quiet = last_msg.elapsed();
                if quiet > DEAD_AFTER { return Exit::Reconnect { healthy: got_any }; }
                // prices flowing says nothing about the account, which is read over REST
                let now_stale = !sent.is_empty() && quiet > STALE_AFTER
                    || has_account && account_at.elapsed() > ACCOUNT_STALE_AFTER;
                if std::mem::replace(&mut stale, now_stale) != now_stale {
                    let status = if now_stale { VenueStatus::Stale } else { VenueStatus::Ok };
                    if send_status(tx, status).await.is_err() { return Exit::Done; }
                }
                if hilo.is_none()
                    && last_hilo.is_none_or(|t| t.elapsed() >= HILO_MIN_GAP)
                    && let Some(symbol) = hl.hilo.stale(&tickers)
                {
                    last_hilo = Some(Instant::now());
                    hilo = Some(Box::pin(hl.refresh_hilo(symbol)));
                }
            }
            _ = tokio::time::sleep_until(account_due), if has_account && account.is_none() => {
                account_due = Instant::now() + ACCOUNT_EVERY;
                let user = user.clone();
                account = Some(Box::pin(async move {
                    match user {
                        Some(u) => hl.account_for(&u).await,
                        None => Ok(parse::no_account()),
                    }
                }));
            }
            res = async { account.as_mut().expect("guarded").await }, if account.is_some() => {
                account = None;
                match res {
                    Ok(a) => {
                        account_at = Instant::now();
                        if tx.send(Event::Account(a)).await.is_err() { return Exit::Done; }
                    }
                    Err(e) => {
                        tracing::warn!(%e, "hyperliquid: account read failed; retrying");
                        account_due = account_due.min(Instant::now() + ACCOUNT_RETRY);
                    }
                }
            }
            _ = async { hilo.as_mut().expect("guarded").await }, if hilo.is_some() => hilo = None,
            r = subs.changed() => {
                if r.is_err() { return Exit::Done; }
                changed = true;
            }
            // another account: start clean
            r = user_changes.changed() => {
                return if r.is_err() { Exit::Done } else { Exit::Reconnect { healthy: true } };
            }
            _ = tx.closed() => return Exit::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_model::Pubkey;

    #[test]
    fn account_streams_need_a_linked_user() {
        let subs = [
            Subscription::Account {
                owner: Pubkey([0; 32]),
            },
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1s".into(),
            },
            Subscription::Book {
                symbol: "SOL".into(),
            },
        ];
        assert_eq!(wanted(&subs, None).len(), 1);
        assert_eq!(wanted(&subs, Some("0xabc")).len(), 4);
    }

    #[test]
    fn messages_become_events() {
        let trades = json!({"channel":"trades","data":[
            {"coin":"SOL","side":"A","px":"59","sz":"2","time":2},
            {"coin":"SOL","side":"B","px":"58","sz":"1","time":1}]});
        let list = events(&trades).unwrap();
        let [Event::Trades { market_id, trades }] = &list[..] else {
            panic!("{list:?}")
        };
        assert_eq!((market_id.as_str(), trades[0].time), ("hyperliquid:SOL", 1));
        assert!(events(&json!({"channel":"orderUpdates","data":[]})).is_none());
        assert!(events(&json!({"channel":"pong"})).unwrap().is_empty());
    }
}
