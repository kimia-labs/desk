//! `solana` venue streams: CoinGecko socket for a capped few, REST polling for the rest and
//! whenever the socket is down. Pool stats have no socket channel and are always polled.

mod plan;
pub(crate) mod poll;
mod socket;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use desk_model::{Event, Market, Result, Subscription, Venue, VenueId};
use desk_wire::StreamEvent;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior};

use super::limit::Class;
use super::spot::{MULTI_MAX, SpotVenue};
use super::{CoinGecko, candles};
use crate::history::{interval_secs, now_secs};
use crate::hub::{Hub, Topic};
use plan::{Feed, plan};
use socket::{Msg, Socket, Wire};

/// Each polled feed costs a credit per tick: 6/min, the chart/tape/pressure budget lines.
const POLL_EVERY: Duration = Duration::from_secs(10);
const SOCKET_RETRY: Duration = Duration::from_secs(30);

/// Runs `SpotVenue::run`: streams the desired subscriptions until the hub drops them.
pub async fn run(
    venue: &SpotVenue,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) -> Result<()> {
    let cg = &venue.cg;
    let mut state = State::default();
    let mut socket: Option<Socket> = None;
    let mut retry_at = Instant::now();
    let mut poll = tokio::time::interval(POLL_EVERY);
    poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let want = subs.borrow_and_update().clone();
        let mut p = plan(
            &want,
            &state.live,
            socket.is_some() || Instant::now() >= retry_at,
        );
        if !p.live.is_empty() && socket.is_none() {
            match Socket::connect(&cg.client).await {
                Ok(s) => socket = Some(s),
                Err(e) => {
                    tracing::warn!(error = %e, "CoinGecko socket down; polling");
                    retry_at = Instant::now() + SOCKET_RETRY;
                    p = plan(&want, &state.live, false);
                }
            }
        }
        state.live = p.live;
        let wires = state.wires(cg).await;
        if let Some(s) = &mut socket
            && let Err(e) = s.sync(&wires).await
        {
            tracing::warn!(error = %e, "CoinGecko socket lost; polling");
            (socket, retry_at) = (None, Instant::now() + SOCKET_RETRY);
            continue;
        }
        tokio::select! {
            changed = subs.changed() => if changed.is_err() {
                return Ok(());
            },
            text = recv(&mut socket) => match text {
                Some(text) => {
                    for ev in state.route(cg, &text) {
                        tx.send(ev).await.map_err(|_| closed())?;
                    }
                }
                None => {
                    tracing::warn!("CoinGecko socket closed; polling");
                    (socket, retry_at) = (None, Instant::now() + SOCKET_RETRY);
                }
            },
            _ = poll.tick() => {
                for ev in state.poll(venue, &p.polled).await {
                    tx.send(ev).await.map_err(|_| closed())?;
                }
            }
        }
    }
}

/// Polls pool stats for held `pool_stats` topics until the hub goes away.
pub async fn pool_stats(cg: Arc<CoinGecko>, hub: Arc<Hub>) {
    let mut held = hub.cg_upstream();
    let mut tick = tokio::time::interval(POLL_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let pools: Vec<String> = held
            .borrow_and_update()
            .iter()
            .filter_map(|t| match t {
                Topic::PoolStats { pool } => Some(pool.clone()),
                _ => None,
            })
            .collect();
        if pools.is_empty() {
            if held.changed().await.is_err() {
                return;
            }
            continue;
        }
        tick.tick().await;
        let pools: Vec<&str> = pools.iter().map(String::as_str).collect();
        for chunk in pools.chunks(MULTI_MAX) {
            match poll::stats(&cg.client, chunk).await {
                Ok(stats) => stats
                    .into_iter()
                    .for_each(|s| hub.publish_stream(StreamEvent::PoolStats(s))),
                Err(e) => tracing::warn!(error = %e, "pool stats poll failed"),
            }
        }
    }
}

#[derive(Default)]
struct State {
    live: BTreeSet<Feed>,
    /// Mint → primary pool, resolved once per mint.
    pools: HashMap<String, String>,
    /// Mint → newest polled trade (unix ms), so each print goes out once.
    last_trade: HashMap<String, i64>,
}

impl State {
    async fn pool(&mut self, cg: &CoinGecko, mint: &str) -> Option<String> {
        if let Some(pool) = self.pools.get(mint) {
            return Some(pool.clone());
        }
        match cg.token(mint, Class::System).await {
            Ok(t) => {
                let pool = t.market.pool?;
                self.pools.insert(mint.to_owned(), pool.clone());
                Some(pool)
            }
            Err(e) => {
                tracing::warn!(error = %e, "spot pool lookup failed");
                None
            }
        }
    }

    async fn wires(&mut self, cg: &CoinGecko) -> BTreeSet<Wire> {
        let mut out = BTreeSet::new();
        for feed in self.live.clone() {
            let wire = match feed {
                Feed::Trades { mint } => {
                    self.pool(cg, &mint).await.map(|pool| Wire::Trades { pool })
                }
                Feed::Candles { mint, interval } => self
                    .pool(cg, &mint)
                    .await
                    .map(|pool| Wire::Candles { pool, interval }),
                Feed::Ticker { .. } => None,
            };
            out.extend(wire);
        }
        out
    }

    /// Live feeds of `pool` as (mint, feed).
    fn mints_of<'a>(&'a self, pool: &'a str) -> impl Iterator<Item = (&'a str, &'a Feed)> {
        self.live.iter().filter_map(move |f| {
            let (Feed::Trades { mint } | Feed::Candles { mint, .. }) = f else {
                return None;
            };
            (self.pools.get(mint).map(String::as_str) == Some(pool)).then_some((mint.as_str(), f))
        })
    }

    fn route(&self, cg: &CoinGecko, text: &str) -> Vec<Event> {
        let Some(msg) = socket::parse(text) else {
            return vec![];
        };
        cg.client.ws_message();
        let id = |mint: &str| Market::make_id(VenueId::Solana, mint);
        match msg {
            Msg::Trade { pool, trade } => self
                .mints_of(&pool)
                .filter(|(_, f)| matches!(f, Feed::Trades { .. }))
                .map(|(mint, _)| Event::Trades {
                    market_id: id(mint),
                    trades: vec![trade.clone()],
                })
                .collect(),
            Msg::Candle {
                pool,
                interval,
                candle,
            } => self
                .mints_of(&pool)
                .filter(|(_, f)| matches!(f, Feed::Candles { interval: i, .. } if *i == interval))
                .map(|(mint, _)| Event::Candle {
                    market_id: id(mint),
                    interval: interval.clone(),
                    candle: candle.clone(),
                })
                .collect(),
        }
    }

    async fn poll(&mut self, venue: &SpotVenue, feeds: &BTreeSet<Feed>) -> Vec<Event> {
        let cg = &venue.cg;
        let mut out = vec![];
        let tickers = feeds.iter().any(|f| matches!(f, Feed::Ticker { .. }));
        if tickers && let Ok(all) = venue.tickers().await {
            let held = |id: &str| {
                feeds.iter().any(
                    |f| matches!(f, Feed::Ticker { mint } if Market::make_id(VenueId::Solana, mint) == id),
                )
            };
            out.extend(
                all.into_iter()
                    .filter(|t| held(&t.market_id))
                    .map(Event::Ticker),
            );
        }
        for feed in feeds {
            let result = match feed {
                Feed::Ticker { .. } => continue,
                Feed::Trades { mint } => self.poll_trades(cg, mint).await,
                Feed::Candles { mint, interval } => self.poll_candles(cg, mint, interval).await,
            };
            match result {
                Ok(events) => out.extend(events),
                Err(e) => tracing::warn!(error = %e, "spot poll failed"),
            }
        }
        out
    }

    async fn poll_trades(&mut self, cg: &CoinGecko, mint: &str) -> Result<Vec<Event>> {
        let Some(pool) = self.pool(cg, mint).await else {
            return Ok(vec![]);
        };
        let last = self.last_trade.get(mint).copied().unwrap_or(0);
        let trades: Vec<_> = poll::trades(&cg.client, &pool)
            .await?
            .into_iter()
            .filter(|t| t.time > last)
            .collect();
        let Some(newest) = trades.last() else {
            return Ok(vec![]);
        };
        self.last_trade.insert(mint.to_owned(), newest.time);
        Ok(vec![Event::Trades {
            market_id: Market::make_id(VenueId::Solana, mint),
            trades,
        }])
    }

    /// The forming bar (and the one before it, which may have just closed).
    async fn poll_candles(
        &mut self,
        cg: &CoinGecko,
        mint: &str,
        interval: &str,
    ) -> Result<Vec<Event>> {
        let (Some(pool), Some(step)) = (self.pool(cg, mint).await, interval_secs(interval)) else {
            return Ok(vec![]);
        };
        let now = now_secs();
        let bars = candles::pool_candles(
            &cg.client,
            &pool,
            interval,
            now - 2 * step,
            now,
            Class::System,
        )
        .await?;
        Ok(bars
            .into_iter()
            .map(|candle| Event::Candle {
                market_id: Market::make_id(VenueId::Solana, mint),
                interval: interval.to_owned(),
                candle,
            })
            .collect())
    }
}

async fn recv(socket: &mut Option<Socket>) -> Option<String> {
    match socket {
        Some(s) => s.recv().await,
        None => std::future::pending().await,
    }
}

fn closed() -> desk_model::Error {
    desk_model::Error::Network("event queue closed".into())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    use super::*;
    use crate::Config;
    use crate::coingecko::client::CgClient;
    use crate::coingecko::fake::{Fake, Reply};

    const MINT: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    /// Fake upstream that knows the token; returns the venue and its primary pool.
    async fn venue(fake: &Fake, ws_url: &str) -> (Arc<SpotVenue>, String) {
        let token = format!("/onchain/networks/solana/tokens/{MINT}");
        fake.reply(&format!("{token}/info"), [Reply::fixture("token_fartcoin")]);
        fake.reply(&format!("{token}/pools"), [Reply::fixture("token_pools")]);
        let cfg = Config::from_lookup(|name| match name {
            "CG_API_KEY" => Some("test".into()),
            "CG_BASE_URL" => Some(fake.url.clone()),
            "CG_WS_URL" => Some(ws_url.into()),
            _ => None,
        })
        .unwrap();
        let cg = CoinGecko::new(
            CgClient::new(cfg.cg_api_key.as_ref().unwrap(), &cfg).unwrap(),
            vec![],
        );
        let pool = cg
            .token(MINT, Class::System)
            .await
            .unwrap()
            .market
            .pool
            .unwrap();
        (Arc::new(SpotVenue::new(cg)), pool)
    }

    fn start(
        venue: Arc<SpotVenue>,
        subs: Vec<Subscription>,
    ) -> (watch::Sender<Vec<Subscription>>, mpsc::Receiver<Event>) {
        let (subs_tx, subs_rx) = watch::channel(subs);
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(async move { venue.run(subs_rx, tx).await });
        (subs_tx, rx)
    }

    async fn next(rx: &mut mpsc::Receiver<Event>) -> Event {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("no event")
            .unwrap()
    }

    #[tokio::test]
    async fn polls_trades_when_socket_is_down() {
        let fake = Fake::start().await;
        let (venue, pool) = venue(&fake, "ws://127.0.0.1:9").await;
        let trades = format!("/onchain/networks/solana/pools/{pool}/trades");
        fake.reply(&trades, [Reply::fixture("pool_trades")]);
        let subs = vec![Subscription::Trades {
            symbol: MINT.into(),
        }];
        let (_subs, mut rx) = start(venue, subs);

        let Event::Trades {
            market_id,
            trades: got,
        } = next(&mut rx).await
        else {
            panic!("not trades")
        };
        assert_eq!(market_id, format!("solana:{MINT}"));
        assert_eq!(got.len(), 2);
        assert!(got[0].time <= got[1].time, "oldest first");
    }

    #[tokio::test]
    async fn streams_live_feeds_over_the_socket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_url = format!("ws://{}", listener.local_addr().unwrap());
        let fake = Fake::start().await;
        let (venue, pool) = venue(&fake, &ws_url).await;
        let frame = format!(
            r#"{{"c":"G2","n":"solana","pa":"{pool}","pu":1.5,"t":1797243693000,"to":2.0,"tx":"T1","txf":"W1","ty":"b","vo":3.0}}"#
        );
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(msg)) = ws.next().await {
                if msg.to_text().unwrap_or_default().contains("set_pools") {
                    ws.send(Message::text(frame.clone())).await.unwrap();
                }
            }
        });
        let subs = vec![Subscription::Trades {
            symbol: MINT.into(),
        }];
        let (_subs, mut rx) = start(venue, subs);

        let Event::Trades { trades, .. } = next(&mut rx).await else {
            panic!("not trades")
        };
        assert_eq!(
            (trades[0].price, trades[0].tx.as_deref()),
            (1.5, Some("T1"))
        );
        assert_eq!(
            fake.hits(&format!("/onchain/networks/solana/pools/{pool}/trades")),
            0
        );
    }

    #[tokio::test]
    async fn polls_held_pool_stats() {
        let pool = "58oQChx4yWmvKdwLLZzBi4ChoCc2fqCUWBkwMihLYQo2".to_owned();
        let fake = Fake::start().await;
        let (venue, _) = venue(&fake, "ws://127.0.0.1:9").await;
        fake.reply(
            &format!("/onchain/networks/solana/pools/multi/{pool}"),
            [Reply::fixture("pools_volume")],
        );
        let hub = Hub::new(&[VenueId::Solana]);
        let mut rx = hub.subscribe();
        tokio::spawn(pool_stats(venue.cg.clone(), hub.clone()));
        hub.retopic(&HashSet::new(), &HashSet::from([Topic::PoolStats { pool }]));
        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(&got.event, StreamEvent::PoolStats(s) if s.windows.len() == 6));
    }
}
