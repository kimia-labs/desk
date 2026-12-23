//! Hyperliquid venue for Desk: its own perps, builder-deployed perps and spot. Orders are signed by an "API wallet": a key the user
//! approves on Hyperliquid that trades for their account. The account itself is found from that
//! key, so Desk never sees the main wallet's key. The Solana `owner` the trait passes is unused.

mod accounts;
mod action;
mod guard;
mod markets;
mod order;
mod parse;
mod restore;
mod twap;
mod ws;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use desk_model::candles::{dedup, interval_secs, windows};
use desk_model::intents::{Intents, verdict};
use desk_model::{
    Book, Candle, Decimal, Error, Event, Fill, FillHistory, FundingPayment, FundingRate,
    MarginMode, Market, OnBook, OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus,
    Pubkey, Result, SentStop, Side, Signer, StopCheck, Subscription, Ticker, TimeInForce, TpSl,
    Transfer, TwapRequest, Venue, VenueAccount, VenueId, VenueTwap,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use action::Val;
use order::reject;
use parse::MarketMeta;

pub const MAINNET: &str = "https://api.hyperliquid.xyz";
pub const TESTNET: &str = "https://api.hyperliquid-testnet.xyz";

/// How long a signed action stays valid; covers a Touch ID prompt.
const EXPIRY_MS: u64 = 60_000;
/// A prompt answered this close to expiry isn't sent: late actions cost extra rate limit.
const EXPIRY_MARGIN_MS: u64 = 5_000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const RATE_LIMIT_RETRY_MS: u64 = 10_000;
/// The venue keeps only the newest 5000 bars and returns at most that many.
const CANDLES_MAX: i64 = 5_000;
/// Rows per time-ranged page, and a cap on pages per call.
const PAGE: usize = 500;
const MAX_PAGES: usize = 40;
/// `userFillsByTime` rows per answer, and how many of an account's latest fills it still has.
const FILLS_PAGE: usize = 2_000;
const FILLS_KEPT: usize = 10_000;

#[derive(Clone)]
pub struct Config {
    pub url: String,
    /// Where send records live (`hyperliquid-intents.json`).
    pub state_dir: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: MAINNET.into(),
            state_dir: None,
        }
    }
}

/// What Hyperliquid says about an API wallet's address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Approval {
    /// Never approved, or its approval expired or was removed: the venue answers the same.
    #[default]
    Unknown,
    /// An account of its own, so not an API wallet.
    NotAnAgent,
    /// `valid_until`: unix ms; None when the venue lists no end.
    Approved {
        account: String,
        valid_until: Option<i64>,
    },
}

pub struct Hyperliquid {
    pub(crate) url: String,
    http: reqwest::Client,
    markets: markets::Markets,
    accounts: std::sync::Mutex<accounts::AccountCache>,
    /// What the stream last said runs; None while it is down.
    twaps: std::sync::Mutex<Option<Vec<VenueTwap>>>,
    /// The account traded for (0x address). None until an API wallet is linked.
    pub(crate) user: watch::Sender<Option<String>>,
    intents: Intents,
    last_nonce: AtomicU64,
    pub(crate) hilo: desk_model::HiLoCache,
    guards: std::sync::Mutex<guard::Guards>,
    /// One change to the guards at a time.
    guarding: tokio::sync::Mutex<()>,
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `sent`: the request may already have reached the venue, so failures are ambiguous.
fn http_error(status: u16, body: &str, sent: bool) -> Error {
    let body: String = body.chars().take(200).collect();
    match status {
        429 => Error::RateLimited {
            retry_after_ms: RATE_LIMIT_RETRY_MS,
        },
        451 | 403 => Error::GeoBlocked,
        500.. if sent => Error::Unknown(format!("http {status}: {body}")),
        400..500 if sent => reject("venue", body),
        _ => Error::Http { status, body },
    }
}

impl Hyperliquid {
    /// Every page of an account ledger from `since` (unix ms) on, oldest first.
    async fn ledger(&self, kind: &str, user: &str, since: i64) -> Result<Vec<serde_json::Value>> {
        let mut pages = vec![];
        let mut start = since;
        for _ in 0..MAX_PAGES {
            let v = self
                .info(json!({"type": kind, "user": user, "startTime": start}))
                .await?;
            let rows = v.as_array().map(Vec::len).unwrap_or_default();
            let last = v[rows.saturating_sub(1)]["time"].as_i64();
            pages.push(v);
            match last {
                Some(t) if rows >= PAGE => start = t + 1,
                _ => return Ok(pages),
            }
        }
        // half a history would be a wrong total
        Err(Error::too_long(kind))
    }

    pub fn new(cfg: Config) -> Self {
        Self {
            url: cfg.url,
            http: reqwest::Client::builder()
                .timeout(HTTP_TIMEOUT)
                .build()
                .unwrap_or_default(),
            markets: Default::default(),
            accounts: Default::default(),
            twaps: Default::default(),
            user: watch::Sender::new(None),
            intents: Intents::load(cfg.state_dir, "hyperliquid-intents.json"),
            last_nonce: AtomicU64::new(0),
            hilo: Default::default(),
            guards: Default::default(),
            guarding: Default::default(),
        }
    }

    /// The account orders and balances belong to. The stream reconnects for it.
    pub fn set_user(&self, user: Option<String>) {
        self.user.send_if_modified(|u| {
            let changed = *u != user;
            *u = user;
            changed
        });
    }

    fn current_user(&self) -> Result<String> {
        self.user.borrow().clone().ok_or(Error::NotOnboarded)
    }

    /// Which account approved an API wallet, and until when. Read-only, no signature.
    pub async fn approval(&self, agent: &str) -> Result<Approval> {
        let role = self
            .info(json!({"type": "userRole", "user": agent}))
            .await?;
        match role["role"].as_str() {
            Some("agent") => {}
            Some("missing") => return Ok(Approval::Unknown),
            Some(_) => return Ok(Approval::NotAnAgent),
            None => return Err(Error::Decode("userRole without a role".into())),
        }
        let account = role["data"]["user"]
            .as_str()
            .ok_or_else(|| Error::Decode("API wallet without an account".into()))?
            .to_owned();
        let agents = self
            .info(json!({"type": "extraAgents", "user": account}))
            .await?;
        // An API wallet approved without a name isn't listed.
        let valid_until = agents
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| {
                a["address"]
                    .as_str()
                    .is_some_and(|x| x.eq_ignore_ascii_case(agent))
            })
            .and_then(|a| a["validUntil"].as_i64());
        Ok(Approval::Approved {
            account,
            valid_until,
        })
    }

    async fn post(&self, path: &str, body: &Value, sent: bool) -> Result<Value> {
        let lost = |e: reqwest::Error| {
            let e = e.without_url();
            match sent && !e.is_connect() {
                true => Error::Unknown(e.to_string()),
                false if e.is_timeout() => Error::Timeout,
                false => Error::Network(e.to_string()),
            }
        };
        let res = (self.http.post(format!("{}{path}", self.url)))
            .json(body)
            .send()
            .await
            .map_err(lost)?;
        let status = res.status();
        let text = res.text().await.map_err(lost)?;
        if !status.is_success() {
            return Err(http_error(status.as_u16(), &text, sent));
        }
        serde_json::from_str(&text).map_err(|e| match sent {
            true => Error::Unknown(format!("unreadable answer: {e}")),
            false => Error::Decode(e.to_string()),
        })
    }

    async fn info(&self, body: Value) -> Result<Value> {
        self.post("/info", &body, false).await
    }

    fn nonce(&self) -> u64 {
        let now = now_ms().max(0) as u64;
        let step = |last: u64| Some(now.max(last + 1));
        match self
            .last_nonce
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, step)
        {
            Ok(last) | Err(last) => now.max(last + 1),
        }
    }

    /// Signs and sends one action; returns `response`. `client_ids` are recorded first, so
    /// `order_status` can later prove an order never landed.
    async fn send(&self, action: &Val, client_ids: &[&str], signer: &dyn Signer) -> Result<Value> {
        let nonce = self.nonce();
        let expires = nonce + EXPIRY_MS;
        let mainnet = self.url != TESTNET;
        let body = action::signed(action, nonce, Some(expires), mainnet, signer).await?;
        if now_ms() as u64 + EXPIRY_MARGIN_MS > expires {
            return Err(Error::Signer("approval took too long; nothing sent".into()));
        }
        for id in client_ids {
            self.intents.record(id, expires as i64, now_ms())?;
        }
        let mut v = self.post("/exchange", &body, true).await?;
        match v["status"].as_str() {
            Some("ok") => Ok(v["response"].take()),
            Some("err") => {
                let why = v["response"].as_str().unwrap_or("refused without a reason");
                if why.contains("API Wallet") && why.contains("does not exist") {
                    return Err(reject(
                        "agent_gone",
                        "Hyperliquid no longer accepts this API wallet: its approval expired or \
                         was removed. Set up a new one in Settings, Venues",
                    ));
                }
                Err(reject("venue", why))
            }
            _ => Err(Error::Unknown(format!("unexpected answer {v}"))),
        }
    }

    pub(crate) async fn refresh_hilo(&self, symbol: String) {
        let now = now_ms() / 1000;
        let bars = self.candles(&symbol, "1h", now - 86_400, now).await;
        self.hilo.put(symbol, bars.as_deref().ok());
    }

    /// Changes leverage where the request asks for another one than the account has.
    async fn set_leverage(
        &self,
        m: &MarketMeta,
        want: u32,
        user: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        if want == 0 || want > m.max_leverage {
            return Err(reject(
                "local_leverage",
                format!("{} allows 1 to {}x", m.symbol, m.max_leverage),
            ));
        }
        let (now, isolated) = self.leverage_now(user, &m.symbol).await?;
        if now == want {
            return Ok(());
        }
        // the margin mode is the trader's own setting: keep it
        let is_cross = !isolated && !m.isolated_only;
        self.send(
            &order::leverage_action(m.asset, want, is_cross),
            &[],
            signer,
        )
        .await
        .map(drop)
        .map_err(|e| match e {
            Error::Rejected { code, message } => Error::Rejected {
                code,
                message: format!("leverage not changed, order not sent: {message}"),
            },
            // the order was never sent, so its own outcome is known
            e => Error::Other(format!("leverage change failed, order not sent: {e}")),
        })
    }

    /// A client id used before: the order it already made, or why it can't be sent again.
    async fn earlier(&self, user: &str, client_id: &str) -> Result<Option<OrderResult>> {
        if self.intents.deadline(client_id).is_none() {
            return Ok(None);
        }
        self.status_of(user, client_id).await
    }

    async fn status_of(&self, user: &str, client_id: &str) -> Result<Option<OrderResult>> {
        let found = self
            .lookup(user, client_id)
            .await
            .map_err(|e| Error::Unknown(format!("cannot check venue: {e}")))?;
        verdict(found, self.intents.deadline(client_id), now_ms())
    }

    async fn lookup(&self, user: &str, client_id: &str) -> Result<Option<OrderResult>> {
        let oid = order::cloid(client_id)?;
        let v = self
            .info(json!({"type": "orderStatus", "user": user, "oid": oid}))
            .await?;
        let Some(mut r) = parse::order_status(&v, client_id)? else {
            return Ok(None);
        };
        if r.filled_size > 0.0
            && let Some(oid) = &r.venue_order_id
            && let Ok(fills) = self.info(json!({"type": "userFills", "user": user})).await
        {
            r.avg_price = average_fill(&fills, oid);
        }
        Ok(Some(r))
    }

    /// One result per item, in order. One action = all or nothing on the wire.
    async fn send_orders(
        &self,
        items: &[(&OrderRequest, order::Built)],
        user: &str,
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let grouping = match items {
            [(_, one)] if one.orders.len() > 1 => "normalTpsl",
            _ => "na",
        };
        for (req, _) in items {
            self.note_coin(user, &req.symbol);
        }
        let orders = items.iter().flat_map(|(_, b)| b.orders.clone()).collect();
        let ids: Vec<&str> = items.iter().map(|(r, _)| r.client_id.as_str()).collect();
        let answer = self
            .send(&order::order_action(orders, grouping), &ids, signer)
            .await;
        let answer = match answer {
            Ok(a) => a,
            Err(e @ Error::Unknown(_)) => {
                let mut out = vec![];
                for (req, built) in items {
                    let mut found = self.find_after_loss(user, &req.client_id).await;
                    if let Some(r) = &mut found {
                        self.protect_part_fill(req, built, r, signer).await;
                    }
                    out.push(found.ok_or(e.clone()));
                }
                return out;
            }
            Err(e) => return items.iter().map(|_| Err(e.clone())).collect(),
        };
        let statuses = &answer["data"]["statuses"];
        let mut out = vec![];
        for (i, (req, built)) in items.iter().enumerate() {
            let placed = (statuses.get(i))
                .ok_or_else(|| Error::Unknown("no answer for this order".into()))
                .and_then(|s| parse::placed(s, &req.client_id, built.size));
            let mut placed = match placed {
                Ok(p) => p,
                Err(e) => {
                    out.push(Err(e));
                    continue;
                }
            };
            // its take-profit / stop-loss answers follow a lone order's own, the stop last
            for n in 1..built.orders.len() {
                if let Some(e) = statuses[n]["error"].as_str() {
                    let is_stop = req.stop_loss.is_some() && n + 1 == built.orders.len();
                    placed.message = Some(unguarded(is_stop, &reject("venue", e)));
                }
            }
            self.protect_part_fill(req, built, &mut placed, signer)
                .await;
            out.push(Ok(placed));
        }
        out
    }

    /// The venue starts an order's take-profit / stop-loss only once ALL of it filled, so a part
    /// fill gets its own right away (see `guard`).
    async fn protect_part_fill(
        &self,
        req: &OrderRequest,
        built: &order::Built,
        placed: &mut OrderResult,
        signer: &dyn Signer,
    ) {
        let filled = Decimal::try_from(placed.filled_size).unwrap_or_default();
        if built.orders.len() < 2 || filled <= Decimal::ZERO || filled >= built.size {
            return;
        }
        let legs = [(&req.take_profit, "tp"), (&req.stop_loss, "sl")];
        let fill = guard::Fill {
            entry: (placed.venue_order_id.as_deref())
                .and_then(|id| id.parse().ok())
                .unwrap_or_default(),
            coin: &req.symbol,
            buy: req.side != OrderSide::Buy,
            filled,
            size: filled,
            legs: (legs.into_iter())
                .filter_map(|(leg, kind)| Some((leg.clone()?, kind)))
                .collect(),
        };
        if let Err(e) = self.guard(&fill, None, signer).await {
            placed.message = Some(unguarded(req.stop_loss.is_some(), &e));
        }
    }

    async fn place_exits(
        &self,
        legs: Vec<action::Val>,
        grouping: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let answer = self
            .send(&order::order_action(legs, grouping), &[], signer)
            .await?;
        let refused = answer["data"]["statuses"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|s| s["error"].as_str());
        refused.map_or(Ok(()), |e| Err(reject("venue", e)))
    }

    /// Maybe delivered: look for the order a few times, never send it again.
    async fn find_after_loss(&self, user: &str, client_id: &str) -> Option<OrderResult> {
        for wait in [500, 1_500, 3_000] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            if let Ok(Some(r)) = self.lookup(user, client_id).await {
                return Some(r);
            }
        }
        None
    }

    /// `(asset, order id, raw row)` of every open order, on one symbol or all. Outcome tokens are
    /// left out; an order on a market Desk can't name is an error, not a silence.
    async fn open_rows(&self, user: &str, symbol: Option<&str>) -> Result<Vec<(u64, u64, Value)>> {
        let assets: HashMap<String, u64> = self
            .metas()
            .await?
            .into_iter()
            .map(|m| (m.symbol, m.asset))
            .collect();
        let v = self.orders(user).await?;
        let mut out = vec![];
        for r in v.as_array().into_iter().flatten() {
            let coin = r["coin"].as_str().unwrap_or_default();
            if parse::is_outcome(coin) || symbol.is_some_and(|s| s != coin) {
                continue;
            }
            match (assets.get(coin), r["oid"].as_u64()) {
                (Some(asset), Some(oid)) => out.push((*asset, oid, r.clone())),
                _ => {
                    return Err(Error::Other(format!(
                        "there is an order on {coin}, a market that could not be read"
                    )));
                }
            }
        }
        Ok(out)
    }

    /// How many were cancelled, and the first refusal.
    async fn cancel(
        &self,
        ids: &[(u64, u64)],
        signer: &dyn Signer,
    ) -> Result<(u32, Option<Error>)> {
        if ids.is_empty() {
            return Ok((0, None));
        }
        let answer = self.send(&order::cancel_action(ids), &[], signer).await?;
        let statuses = answer["data"]["statuses"]
            .as_array()
            .ok_or_else(|| Error::Unknown("cancel answer unreadable".into()))?;
        let done = statuses.iter().filter(|s| *s == "success").count();
        let refused = statuses
            .iter()
            .find_map(|s| s["error"].as_str())
            .map(|e| reject("venue", e));
        Ok((done as u32, refused))
    }

    /// Cancels `(asset, order id, raw row)` orders. The venue drops the take-profit / stop-loss of
    /// a cancelled entry even when part of it filled, so that part gets them back.
    async fn cancel_rows(
        &self,
        user: &str,
        rows: &[(u64, u64, Value)],
        signer: &dyn Signer,
    ) -> Result<(u32, Option<Error>)> {
        let ids: Vec<_> = rows.iter().map(|(asset, oid, _)| (*asset, *oid)).collect();
        let done = self.cancel(&ids, signer).await?;
        for (_, oid, row) in rows {
            let children = row["children"].as_array().map_or(&[][..], Vec::as_slice);
            if children.is_empty() {
                continue;
            }
            // it can have filled further before the cancel landed
            let now = self
                .info(json!({"type": "orderStatus", "user": user, "oid": oid}))
                .await;
            let now = now.map(|v| v["order"]["order"].clone()).ok();
            let now = now.filter(|o| o["sz"].is_string()).unwrap_or(row.clone());
            let filled = guard::filled(&now);
            let size = parse::dec(&now, "origSz").unwrap_or_default();
            if filled <= Decimal::ZERO || filled >= size {
                continue;
            }
            let fill = guard::Fill::of_row(*oid, row, filled, filled);
            // unread: a second exit is better than none
            let open = self.open_rows(user, Some(fill.coin)).await.ok();
            (self.guard(&fill, open.as_deref(), signer).await).map_err(|e| {
                Error::Other(format!(
                    "order cancelled. {}",
                    unguarded(fill.has_stop(), &e)
                ))
            })?;
        }
        Ok(done)
    }
}

fn order_id(id: &str) -> Result<u64> {
    id.parse()
        .map_err(|_| reject("local_order_id", "bad order id"))
}

/// What the trader must know when an exit didn't go in.
fn unguarded(is_stop: bool, e: &Error) -> String {
    match (is_stop, e) {
        (true, Error::Unknown(_)) => {
            format!("The position may have NO stop-loss: check it now ({e})")
        }
        (true, _) => format!("The position has NO stop-loss: set one now ({e})"),
        (false, _) => format!("The take-profit was not set ({e})"),
    }
}

/// Size-weighted price of one order's fills.
fn average_fill(fills: &Value, oid: &str) -> Option<f64> {
    let (cost, size) = fills
        .as_array()?
        .iter()
        .filter(|f| f["oid"].as_u64().is_some_and(|o| o.to_string() == oid))
        .filter_map(|f| Some((parse::num(f, "px")?, parse::num(f, "sz")?)))
        .fold((0.0, 0.0), |(c, s), (px, sz)| (c + px * sz, s + sz));
    (size > 0.0).then(|| cost / size)
}

#[async_trait]
impl Venue for Hyperliquid {
    fn id(&self) -> VenueId {
        VenueId::Hyperliquid
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        Ok((self.load().await?.iter())
            .filter(|(m, _)| !m.delisted)
            .map(|(m, v)| parse::market(m, parse::num(v, "markPx").unwrap_or_default()))
            .collect())
    }

    async fn tickers(&self) -> Result<Vec<Ticker>> {
        let now = now_ms();
        Ok((self.load().await?.iter())
            .filter(|(m, _)| !m.delisted)
            .filter_map(|(m, v)| parse::ticker(&m.symbol, v, now))
            .map(|mut t| {
                let symbol = t.market_id.split_once(':').map(|(_, s)| s.to_owned());
                self.hilo.fill(&symbol.unwrap_or_default(), &mut t);
                t
            })
            .collect())
    }

    async fn book(&self, symbol: &str) -> Result<Book> {
        parse::book(&self.info(json!({"type": "l2Book", "coin": symbol})).await?)
    }

    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        let step = interval_secs(interval)
            .filter(|_| interval != "1s")
            .ok_or_else(|| reject("unsupported", format!("no {interval} candles here")))?;
        // older bars than the newest 5000 don't exist
        let from = from.max(now_ms() / 1000 - step * CANDLES_MAX);
        let mut bars = vec![];
        for (a, b) in windows(from, to, step, CANDLES_MAX) {
            let req = json!({"coin": symbol, "interval": interval, "startTime": a * 1000, "endTime": b * 1000});
            let v = self
                .info(json!({"type": "candleSnapshot", "req": req}))
                .await?;
            bars.extend(v.as_array().into_iter().flatten().filter_map(parse::candle));
        }
        Ok(dedup(bars))
    }

    async fn account(&self, _owner: &Pubkey) -> Result<VenueAccount> {
        match self.current_user() {
            Ok(user) => self.account_for(&user).await,
            Err(_) => Ok(parse::no_account()),
        }
    }

    async fn fills(&self, _owner: &Pubkey) -> Result<Vec<Fill>> {
        let Ok(user) = self.current_user() else {
            return Ok(vec![]);
        };
        parse::fills(
            &self
                .info(json!({"type": "userFills", "user": user}))
                .await?,
        )
    }

    /// Pages come oldest first. The next one starts at the last one's time, not after it: more
    /// fills may share that millisecond.
    async fn fills_since(&self, _owner: &Pubkey, since: i64) -> Result<FillHistory> {
        let mut out = FillHistory {
            fills: vec![],
            complete_from: since,
        };
        let Ok(user) = self.current_user() else {
            return Ok(out);
        };
        let mut seen = std::collections::HashSet::new();
        let mut oldest = None;
        let mut start = since;
        loop {
            let v = self
                .info(json!({"type": "userFillsByTime", "user": user, "startTime": start}))
                .await?;
            let (fills, rows) = parse::every_fill(&v)?;
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                break;
            };
            oldest = oldest.or(Some(first.1));
            let before = seen.len();
            seen.extend(rows.iter().copied());
            out.fills.extend(fills);
            if rows.len() < FILLS_PAGE {
                break;
            }
            if last.1 <= start || last.1 < first.1 || seen.len() == before {
                return Err(Error::Decode("fills by time: pages don't move on".into()));
            }
            start = last.1;
        }
        let mut kept = std::collections::HashSet::new();
        out.fills
            .retain(|f| kept.insert((f.id.clone(), f.side == OrderSide::Buy)));
        if let Some(t) = oldest.filter(|_| seen.len() >= FILLS_KEPT) {
            out.complete_from = since.max(t + 1);
        }
        Ok(out)
    }

    async fn funding_history(&self, symbol: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        let mut out: Vec<FundingRate> = vec![];
        let mut start = from;
        for _ in 0..MAX_PAGES {
            let v = self
                .info(json!({"type": "fundingHistory", "coin": symbol, "startTime": start, "endTime": to}))
                .await?;
            let page = parse::funding_rates(&v)?;
            let full = page.len() >= PAGE;
            let last = page.last().map(|r| r.time);
            out.extend(page);
            match last {
                Some(t) if full && t < to => start = t + 1,
                _ => break,
            }
        }
        Ok(out)
    }

    async fn funding_payments(&self, _owner: &Pubkey, since: i64) -> Result<Vec<FundingPayment>> {
        let Ok(user) = self.current_user() else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for page in self.ledger("userFunding", &user, since).await? {
            out.extend(parse::funding_payments(&page)?);
        }
        Ok(out)
    }

    async fn transfers(&self, _owner: &Pubkey, since: i64) -> Result<Vec<Transfer>> {
        let Ok(user) = self.current_user() else {
            return Ok(vec![]);
        };
        let mode = self
            .info(json!({"type": "userAbstraction", "user": user}))
            .await?;
        let unified = parse::is_unified(mode.as_str().unwrap_or_default());
        let mut out = vec![];
        for page in self
            .ledger("userNonFundingLedgerUpdates", &user, since)
            .await?
        {
            out.extend(parse::transfers(&page, &user, unified)?);
        }
        Ok(out)
    }

    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        ws::run(self, subs, tx).await
    }

    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        self.place_orders(std::slice::from_ref(req), signer)
            .await
            .pop()
            .unwrap_or_else(|| Err(Error::Other("no result".into())))
    }

    /// Plain orders go out as one signed action; one with a take-profit / stop-loss needs its
    /// own. Leverage changes go first; when one is refused, that market's orders aren't sent.
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let user = match self.current_user() {
            Ok(u) => u,
            Err(e) => return reqs.iter().map(|_| Err(e.clone())).collect(),
        };
        let mut out: Vec<Option<Result<OrderResult>>> = reqs.iter().map(|_| None).collect();
        let mut leverage: HashMap<&str, Result<()>> = HashMap::new();
        let mut plain = vec![];
        for (i, req) in reqs.iter().enumerate() {
            let built = async {
                if let Some(earlier) = self.earlier(&user, &req.client_id).await? {
                    return Ok(Err(earlier));
                }
                let m = self.meta(&req.symbol).await?;
                let mark = match req.kind {
                    OrderKind::Market { .. } => self.mark(&m).await?,
                    _ => Decimal::ZERO,
                };
                Ok(Ok((order::build(req, &m, mark)?, m)))
            };
            let (built, m) = match built.await {
                Ok(Ok(b)) => b,
                Ok(Err(earlier)) => {
                    out[i] = Some(Ok(earlier));
                    continue;
                }
                Err(e) => {
                    out[i] = Some(Err(e));
                    continue;
                }
            };
            if let Some(want) = req.leverage.filter(|_| !req.reduce_only) {
                if !leverage.contains_key(req.symbol.as_str()) {
                    let r = self.set_leverage(&m, want, &user, signer).await;
                    leverage.insert(&req.symbol, r);
                }
                if let Some(Err(e)) = leverage.get(req.symbol.as_str()) {
                    out[i] = Some(Err(e.clone()));
                    continue;
                }
            }
            if built.orders.len() > 1 {
                out[i] = self.send_orders(&[(req, built)], &user, signer).await.pop();
            } else {
                plain.push((i, (req, built)));
            }
        }
        if !plain.is_empty() {
            let (at, items): (Vec<usize>, Vec<_>) = plain.into_iter().unzip();
            let results = self.send_orders(&items, &user, signer).await;
            for (i, r) in at.into_iter().zip(results) {
                out[i] = Some(r);
            }
        }
        out.into_iter()
            .map(|r| r.unwrap_or_else(|| Err(Error::Unknown("no result".into()))))
            .collect()
    }

    async fn cancel_order(
        &self,
        symbol: &str,
        venue_order_id: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let oid = order_id(venue_order_id)?;
        let m = self.meta(symbol).await?;
        let user = self.current_user()?;
        // only for its take-profit / stop-loss: a failed read must not stop the cancel
        let row = self
            .info(json!({"type": "orderStatus", "user": user, "oid": oid}))
            .await
            .map(|mut v| v["order"]["order"].take())
            .unwrap_or_default();
        match (self.cancel_rows(&user, &[(m.asset, oid, row)], signer)).await? {
            (1, _) => Ok(()),
            (_, refused) => {
                Err(refused.unwrap_or_else(|| Error::Unknown("cancel answer unreadable".into())))
            }
        }
    }

    async fn on_book(&self, _: &Pubkey, _: &str, venue_order_id: &str) -> Result<Option<OnBook>> {
        let user = self.current_user()?;
        let v = self
            .info(json!({"type": "orderStatus", "user": user, "oid": order_id(venue_order_id)?}))
            .await?;
        let Some(r) = parse::order_status(&v, "")? else {
            return Ok(None);
        };
        Ok(Some(OnBook {
            is_open: matches!(r.status, OrderStatus::Open | OrderStatus::PartiallyFilled),
            left: parse::dec(&v["order"]["order"], "sz")
                .ok_or_else(|| Error::Decode("order size".into()))?,
        }))
    }

    /// Post-only orders without exits: the docs don't say that a modified order keeps its
    /// take-profit / stop-loss, and any other limit would become post-only.
    async fn move_order(
        &self,
        venue_order_id: &str,
        req: &OrderRequest,
        signer: &dyn Signer,
    ) -> Result<Option<OrderResult>> {
        let is_post_only = matches!(
            req.kind,
            OrderKind::Limit {
                tif: TimeInForce::PostOnly,
                ..
            }
        );
        if !is_post_only || req.take_profit.is_some() || req.stop_loss.is_some() {
            return Ok(None);
        }
        let user = self.current_user()?;
        let oid = order_id(venue_order_id)?;
        let m = self.meta(&req.symbol).await?;
        let mut built = order::build(req, &m, Decimal::ZERO)?;
        let action = order::modify_action(oid, built.orders.remove(0));
        match self.send(&action, &[&req.client_id], signer).await {
            Ok(answer) => match answer["data"]["statuses"].get(0) {
                Some(s) => parse::placed(s, &req.client_id, built.size).map(Some),
                None => (self.find_after_loss(&user, &req.client_id).await)
                    .ok_or_else(|| Error::Unknown("no answer for this order".into()))
                    .map(Some),
            },
            Err(e @ Error::Unknown(_)) => {
                (self.find_after_loss(&user, &req.client_id).await.ok_or(e)).map(Some)
            }
            Err(e) => Err(e),
        }
    }

    /// Places the new level first, then cancels the one it replaces: never a moment without a stop.
    async fn set_position_tpsl(
        &self,
        symbol: &str,
        position_side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
        signer: &dyn Signer,
    ) -> Result<()> {
        let user = self.current_user()?;
        let m = self.meta(symbol).await?;
        if m.spot {
            return Err(reject(
                "spot",
                "spot markets have no take-profit or stop-loss",
            ));
        }
        let state = self.perp_state(&user, parse::dex_of(symbol)).await?;
        let is_long = position_side == Side::Long;
        let size = state["assetPositions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| &r["position"])
            .filter(|p| p["coin"] == symbol)
            .find_map(|p| parse::dec(p, "szi"))
            .filter(|s| !s.is_zero() && s.is_sign_positive() == is_long)
            .ok_or_else(|| reject("no_position", format!("no open {symbol} position")))?
            .abs();
        let legs = [(take_profit, "tp"), (stop_loss, "sl")]
            .into_iter()
            .filter_map(|(leg, kind)| leg.map(|l| order::exit(&m, !is_long, size, l, kind, None)))
            .collect::<Result<Vec<_>>>()?;
        if legs.is_empty() {
            return Ok(());
        }
        let replaces = |r: &Value| {
            parse::is_exit(r)
                && r["side"] == if is_long { "A" } else { "B" }
                && if parse::is_take_profit_row(r) {
                    take_profit.is_some()
                } else {
                    stop_loss.is_some()
                }
        };
        let old: HashSet<u64> = (self.open_rows(&user, Some(symbol)).await?.iter())
            .filter(|(_, _, r)| replaces(r))
            .map(|(_, oid, _)| *oid)
            .collect();
        self.place_exits(legs, "positionTpsl", signer).await?;
        if old.is_empty() {
            return Ok(());
        }
        // The venue may have dropped the old one itself: cancel only what is still there.
        let left = async {
            let rows = self.open_rows(&user, Some(symbol)).await?;
            let ids: Vec<(u64, u64)> = (rows.iter())
                .filter(|(_, oid, _)| old.contains(oid))
                .map(|(asset, oid, _)| (*asset, *oid))
                .collect();
            match self.cancel(&ids, signer).await? {
                (_, Some(e)) => Err(e),
                _ => Ok(()),
            }
        };
        left.await.map_err(|e| {
            Error::Other(format!(
                "the new level is set, but the old one is still there too; cancel it in Open orders ({e})"
            ))
        })
    }

    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        let user = self.current_user()?;
        // TWAPs first: they would place new orders. Neither may keep the other from its turn.
        let twaps = self.end_twaps(&user, symbol, signer).await;
        let orders = async {
            let mut rows = self.open_rows(&user, symbol).await?;
            rows.retain(|(_, _, r)| !parse::is_exit(r));
            match self.cancel_rows(&user, &rows, signer).await? {
                (n, Some(e)) => Err(Error::Other(format!(
                    "cancelled {n} of {} orders: {e}",
                    rows.len()
                ))),
                (n, None) => Ok(n),
            }
        };
        match (orders.await, twaps) {
            (Ok(n), Ok(t)) => Ok(n + t),
            (Err(e), Err(t)) => Err(Error::Other(format!("{e}. {t}"))),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    }

    async fn leverage(&self, _owner: &Pubkey, symbol: &str) -> Result<Option<u32>> {
        let Ok(user) = self.current_user() else {
            return Ok(None);
        };
        if parse::is_spot(symbol) {
            return Ok(None);
        }
        Ok(Some(self.leverage_now(&user, symbol).await?.0))
    }

    async fn margin_mode(&self, _owner: &Pubkey, symbol: &str) -> Result<Option<MarginMode>> {
        let Ok(user) = self.current_user() else {
            return Ok(None);
        };
        if parse::is_spot(symbol) {
            return Ok(None);
        }
        let isolated =
            self.meta(symbol).await?.isolated_only || self.leverage_now(&user, symbol).await?.1;
        Ok(Some(match isolated {
            true => MarginMode::Isolated,
            false => MarginMode::Cross,
        }))
    }

    async fn set_margin_mode(
        &self,
        symbol: &str,
        mode: MarginMode,
        signer: &dyn Signer,
    ) -> Result<()> {
        let (user, m) = (self.current_user()?, self.meta(symbol).await?);
        self.change_mode(&m, mode, &user, signer).await
    }

    async fn move_margin(
        &self,
        symbol: &str,
        position_side: Side,
        usd: Decimal,
        signer: &dyn Signer,
    ) -> Result<()> {
        let (user, m) = (self.current_user()?, self.meta(symbol).await?);
        self.change_margin(&m, position_side, usd, &user, signer)
            .await
    }

    async fn start_twap(&self, req: &TwapRequest, signer: &dyn Signer) -> Result<String> {
        self.begin_twap(req, &self.current_user()?, signer).await
    }

    async fn cancel_twap(&self, symbol: &str, id: &str, signer: &dyn Signer) -> Result<()> {
        self.current_user()?;
        self.end_twap(symbol, id, signer).await
    }

    async fn schedule_cancel(&self, at: Option<i64>, signer: &dyn Signer) -> Result<()> {
        self.current_user()?;
        self.schedule(at, signer).await
    }

    fn has_unguarded_fills(&self) -> bool {
        self.has_due_guards()
    }

    async fn guard_fills(&self, signer: Option<&dyn Signer>) -> Vec<String> {
        self.run_guards(signer).await
    }

    async fn restore_stops(
        &self,
        entries: &[SentStop],
        signer: Option<&dyn Signer>,
    ) -> Vec<(String, StopCheck)> {
        self.restore(entries, signer).await
    }

    async fn order_status(&self, _owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let user = (self.current_user())
            .map_err(|_| Error::Unknown("no Hyperliquid account linked".into()))?;
        self.status_of(&user, client_id).await
    }
}

#[cfg(test)]
mod tests;
