//! Pacifica perps venue for Desk. REST + WS market data, ed25519-signed JSON orders
//! via `&dyn Signer` (main key or a bound agent key).

mod canonical;
mod funds;
mod margin;
mod order;
mod parse;
mod rest;
mod stream;
mod ws;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_model::candles::{fill_gaps, interval_secs};
use desk_model::intents;
use desk_model::{
    Book, Candle, Decimal, Error, Event, Fill, FillHistory, FundingPayment, FundingRate,
    MarginMode, Market, OnBook, OrderKind, OrderRequest, OrderResult, OrderStatus, Pubkey, Result,
    Side, SignPurpose, Signer, Subscription, Ticker, TimeInForce, TpSl, Transfer, Venue,
    VenueAccount, VenueId,
};
use serde_json::Value;
use tokio::sync::{mpsc, watch};

pub use canonical::{canonical, message as signing_message};
pub use funds::{AccountMeta, DepositConfig, Instruction, Withdrawal};

use canonical::Built;
use parse::MarketMeta;
use rest::{Prio, Rest};

pub const MAINNET_REST: &str = "https://api.pacifica.fi/api/v1";
pub const MAINNET_WS: &str = "wss://ws.pacifica.fi/ws";
pub const TESTNET_REST: &str = "https://test-api.pacifica.fi/api/v1";
pub const TESTNET_WS: &str = "wss://test-ws.pacifica.fi/ws";

/// Signature validity. Room for limiter wait is excluded (credits taken before signing);
/// covers a Touch ID prompt so one action = one prompt (see `signed_bodies`).
const EXPIRY_MS: i64 = 60_000;
/// Rows per `/funding_rate/history` page (the endpoint's max): ~41 days of hourly rates.
const FUNDING_PAGE: u32 = 1_000;
/// Safety cap on funding pages per call: 200k hours (~22 years).
const FUNDING_MAX_PAGES: usize = if cfg!(test) { 5 } else { 200 };
/// `/kline` refuses ranges over 4000 bars.
const KLINE_MAX: i64 = 4_000;
const MARKETS_TTL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone)]
pub struct Config {
    pub rest_url: String,
    pub ws_url: String,
    /// Pacifica "API config key": raises rate limits only, not auth. Sent as `PF-API-KEY`.
    pub api_key: Option<String>,
    /// Put into every order's signed data once the user approved it.
    pub builder_code: Option<String>,
    /// USDC deposit program accounts (default: the live `PCFA5…` program). None disables deposit.
    pub deposit: Option<DepositConfig>,
    /// Solana RPC (Helius) for on-chain checks. Never hardcode; comes from app config.
    pub rpc_url: Option<String>,
    /// Where per-order send records live (`pacifica-intents.json`). Without it they're in-memory
    /// only, and after a restart `order_status` can only answer `Unknown` for earlier orders.
    pub state_dir: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            rest_url: MAINNET_REST.into(),
            ws_url: MAINNET_WS.into(),
            api_key: None,
            builder_code: None,
            deposit: Some(DepositConfig::live()),
            rpc_url: None,
            state_dir: None,
        }
    }
}

pub struct Pacifica {
    cfg: Config,
    rest: Rest,
    markets: tokio::sync::RwLock<(HashMap<String, MarketMeta>, Option<Instant>)>,
    /// Main wallet the agent key trades for. None → the signer is the main wallet.
    main_account: RwLock<Option<Pubkey>>,
    intents: intents::Intents,
    pub(crate) live: stream::Live,
    /// Prices feed has no 24h high/low; filled from 1h candles.
    pub(crate) hilo: desk_model::HiLoCache,
}

impl Pacifica {
    async fn history<T>(
        &self,
        path: &str,
        owner: &Pubkey,
        since: i64,
        parse: fn(&Value, i64) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        match self.pages(path, owner, since, parse).await? {
            (rows, None) => Ok(rows),
            // half a history would be a wrong total
            _ => Err(Error::too_long(path)),
        }
    }

    /// Rows of an account history, newest first: follow `next_cursor` until a page reaches
    /// `since` (or history ends). Second: the oldest row read, when there was more than fits.
    async fn pages<T>(
        &self,
        path: &str,
        owner: &Pubkey,
        since: i64,
        parse: fn(&Value, i64) -> Result<Vec<T>>,
    ) -> Result<(Vec<T>, Option<i64>)> {
        let mut out = vec![];
        let mut reached = None;
        let mut cursor: Option<String> = None;
        for _ in 0..FUNDING_MAX_PAGES {
            let mut q = vec![
                ("account", owner.to_string()),
                ("limit", FUNDING_PAGE.to_string()),
            ];
            q.extend(cursor.take().map(|c| ("cursor", c)));
            let page = match self.rest.get_envelope(path, &q).await {
                Err(Error::NotOnboarded) => return Ok((out, None)),
                r => r?,
            };
            let rows = page["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let oldest = rows.iter().filter_map(|r| r["created_at"].as_i64()).min();
            out.extend(parse(&page["data"], since)?);
            let more = page["has_more"].as_bool().unwrap_or(false);
            cursor = page["next_cursor"].as_str().map(str::to_owned);
            if !more || cursor.is_none() || oldest.is_none_or(|t| t < since) {
                return Ok((out, None));
            }
            reached = oldest;
        }
        Ok((out, reached))
    }

    pub fn new(cfg: Config) -> Self {
        Self {
            rest: Rest::new(&cfg.rest_url, cfg.api_key.as_deref()),
            intents: intents::Intents::load(cfg.state_dir.clone(), "pacifica-intents.json"),
            cfg,
            markets: Default::default(),
            main_account: RwLock::new(None),
            hilo: Default::default(),
            live: Default::default(),
        }
    }

    /// 24h high/low from 1h candles into `hilo`.
    pub(crate) async fn refresh_hilo(&self, symbol: String) -> Result<()> {
        let now = self.rest.now_ms() / 1000;
        let r = self.candles(&symbol, "1h", now - 86_400, now).await;
        self.hilo.put(symbol, r.as_deref().ok());
        r.map(drop)
    }

    /// Cached 24h high/low onto a live ticker.
    pub(crate) fn fill_hilo(&self, t: &mut Ticker) {
        if let Some((_, sym)) = t.market_id.clone().split_once(':') {
            self.hilo.fill(sym, t);
        }
    }

    /// Set the main wallet so orders signed by an agent key go out as `account=main, agent_wallet=agent`.
    pub fn set_main_account(&self, main: Option<Pubkey>) {
        *self.main_account.write().unwrap() = main;
    }

    fn account_for(&self, signer: &dyn Signer) -> Pubkey {
        self.main_account
            .read()
            .unwrap()
            .unwrap_or_else(|| signer.pubkey())
    }

    async fn meta(&self, symbol: &str) -> Result<MarketMeta> {
        {
            let m = self.markets.read().await;
            if let (Some(x), Some(at)) = (m.0.get(symbol), m.1)
                && at.elapsed() < MARKETS_TTL
            {
                return Ok(x.clone());
            }
        }
        self.load_markets().await?;
        // Exact match: symbols are case-sensitive (kBONK) and the venue's spelling is what we sign.
        self.markets
            .read()
            .await
            .0
            .get(symbol)
            .cloned()
            .ok_or_else(|| Error::Rejected {
                code: "unknown_symbol".into(),
                message: format!("Pacifica has no perp {symbol}"),
            })
    }

    async fn load_markets(&self) -> Result<Vec<MarketMeta>> {
        let list = parse::markets(&self.rest.get("/info", &[]).await?)?;
        *self.markets.write().await = (
            list.iter().map(|m| (m.symbol.clone(), m.clone())).collect(),
            Some(Instant::now()),
        );
        Ok(list)
    }

    async fn mark(&self, symbol: &str) -> Result<Decimal> {
        if let Some(mark) = self.live.mark(symbol) {
            return Ok(mark);
        }
        let prices = self.rest.get("/info/prices", &[]).await?;
        prices
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|r| r.get("symbol").and_then(Value::as_str) == Some(symbol))
            })
            .and_then(|r| parse::dec(r, "mark"))
            .ok_or_else(|| Error::Decode(format!("no mark for {symbol}")))
    }

    /// USD open interest per symbol (`open_interest` is base units × mark).
    pub async fn open_interest_usd(&self) -> Result<HashMap<String, f64>> {
        let prices = self.rest.get("/info/prices", &[]).await?;
        Ok(prices
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                Some((
                    r.get("symbol")?.as_str()?.to_string(),
                    parse::open_interest_usd(r)?,
                ))
            })
            .collect())
    }

    /// Credits first, then sign with a fresh timestamp (after Touch ID), then POST.
    /// `account` is the main wallet; a different signer is sent as the agent.
    pub(crate) async fn signed_post(
        &self,
        req: Built,
        account: Pubkey,
        signer: &dyn Signer,
        purpose: SignPurpose,
        prio: Prio,
    ) -> Result<Value> {
        let (bodies, ts) = self
            .sign_ops(&[&req], account, signer, purpose, prio)
            .await?;
        self.post_signed(&req, &bodies[0], ts).await
    }

    /// Credits for every op, then one signature batch (one Touch ID).
    async fn sign_ops(
        &self,
        reqs: &[&Built],
        account: Pubkey,
        signer: &dyn Signer,
        purpose: SignPurpose,
        prio: Prio,
    ) -> Result<(Vec<Value>, i64)> {
        for r in reqs {
            self.rest.acquire(r.path, prio).await?;
        }
        canonical::signed_bodies(reqs, account, signer, purpose, EXPIRY_MS, || {
            self.rest.now_ms()
        })
        .await
    }

    async fn post_signed(&self, req: &Built, body: &Value, ts: i64) -> Result<Value> {
        if req.op.starts_with("create")
            && let Some(cid) = order::client_order_id(req)
        {
            self.intents
                .record(cid, ts + EXPIRY_MS, self.rest.now_ms())?;
        }
        self.deliver(req, body).await
    }

    /// Full REST account state (also seeds the WS account stream).
    pub(crate) async fn account_state(&self, owner: &Pubkey) -> Result<parse::AccountState> {
        let q = [("account", owner.to_string())];
        let changes = self.live.changes();
        let (info, positions, prices, settings, orders) = tokio::join!(
            self.rest.get("/account", &q),
            self.rest.get("/positions", &q),
            self.rest.get("/info/prices", &[]),
            self.rest.get("/account/settings", &q),
            self.rest.get("/orders", &q),
        );
        let info = parse::info_rest(&info?);
        if let Ok(s) = &settings {
            self.live.set_settings(owner, s, changes);
        }
        let positions = parse::positions_rest(&positions?)?;
        let orders = parse::orders_rest(&orders?)?;
        let mut leverage: HashMap<String, f64> = self
            .markets
            .read()
            .await
            .0
            .values()
            .map(|m| (m.symbol.clone(), m.max_leverage as f64))
            .collect();
        if leverage.is_empty() {
            leverage = self
                .load_markets()
                .await?
                .iter()
                .map(|m| (m.symbol.clone(), m.max_leverage as f64))
                .collect();
        }
        // Settings omit markets at default (max) leverage; a failed read keeps the defaults.
        leverage.extend(settings.map(|s| parse::leverages(&s)).unwrap_or_default());
        Ok(parse::AccountState {
            info,
            positions,
            marks: parse::marks(&prices?),
            leverage,
            orders,
        })
    }

    /// Stops and TP/SL cancel through their own op. If the lookup fails, falls back to a plain
    /// cancel: right for every non-trigger order, and the venue refuses it for a trigger.
    async fn is_trigger_order(&self, account: &Pubkey, venue_order_id: &str) -> bool {
        if let Some(known) = self.live.is_trigger(account, venue_order_id) {
            return known;
        }
        let Ok(rows) = self
            .rest
            .get("/orders", &[("account", account.to_string())])
            .await
        else {
            return false;
        };
        parse::orders_rest(&rows)
            .unwrap_or_default()
            .iter()
            .any(|o| o.venue_order_id == venue_order_id && o.order_type.is_trigger())
    }

    /// Builds the order op and, when `req.leverage` differs from the account's, the leverage
    /// change to send first. `settings` caches `/account/settings` across a batch.
    async fn prepare(
        &self,
        req: &OrderRequest,
        account: &Pubkey,
        settings: &mut Option<Value>,
    ) -> Result<Prepared> {
        let m = self.meta(&req.symbol).await?;
        // Lowering leverage on an open position is refused: a close must never depend on it.
        let want_leverage = req.leverage.filter(|_| !req.reduce_only);
        if settings.is_none() && want_leverage.is_some() {
            *settings = self.live.settings(account);
        }
        let mark = async {
            match req.kind {
                OrderKind::Market { .. } => self.mark(&m.symbol).await,
                _ => Ok(Decimal::ZERO),
            }
        };
        let read = async {
            if settings.is_none() && want_leverage.is_some() {
                let q = [("account", account.to_string())];
                *settings = Some(self.rest.get("/account/settings", &q).await?);
            }
            Ok(())
        };
        let (mark, ()) = tokio::try_join!(mark, read)?;
        let order = order::build(req, &m, mark, self.cfg.builder_code.as_deref())?;
        let leverage = match want_leverage {
            Some(want) => {
                let s = settings.as_ref().expect("read above");
                order::build_leverage(&m, want, s)?.map(|(op, cur)| LeverageChange {
                    op,
                    cur,
                    want,
                })
            }
            None => None,
        };
        Ok(Prepared {
            order,
            symbol: m.symbol,
            want_leverage,
            leverage,
            reduce_only: req.reduce_only,
        })
    }

    /// Signs every op with one Touch ID, sends leverage changes first (one per symbol), then the
    /// orders in request order. Leverage is per symbol and applies to the open position too; when
    /// its change fails, that symbol's orders are not sent and say so.
    async fn send_batch(
        &self,
        mut prepared: Vec<Result<Prepared>>,
        account: Pubkey,
        signer: &dyn Signer,
    ) -> Vec<Result<Value>> {
        one_leverage_per_symbol(&mut prepared);
        let ready: Vec<&Prepared> = prepared.iter().filter_map(|p| p.as_ref().ok()).collect();
        let changes: Vec<&LeverageChange> =
            ready.iter().filter_map(|p| p.leverage.as_ref()).collect();
        let ops: Vec<&Built> = changes
            .iter()
            .map(|c| &c.op)
            .chain(ready.iter().map(|p| &p.order))
            .collect();
        let prio = match ready.iter().all(|p| p.reduce_only) {
            true => Prio::Critical,
            false => Prio::Write,
        };
        let signed = match ops.is_empty() {
            true => Ok((vec![], 0)),
            false => {
                self.sign_ops(&ops, account, signer, SignPurpose::Trade, prio)
                    .await
            }
        };
        let (bodies, ts) = match signed {
            Ok(s) => s,
            Err(e) => {
                return prepared
                    .into_iter()
                    .map(|p| p.and(Err(e.clone())))
                    .collect();
            }
        };
        let (change_bodies, order_bodies) = bodies.split_at(changes.len());
        let mut refused: HashMap<&str, Error> = HashMap::new();
        for (c, body) in changes.iter().zip(change_bodies) {
            let symbol = c.op.data["symbol"].as_str().unwrap_or_default();
            self.live.leverage_changed(symbol, None);
            let sent = self.rest.post(c.op.path, body).await;
            if sent.is_ok() {
                self.live.leverage_landed(symbol, c.want);
            }
            if let Err(e) = sent {
                refused.insert(symbol, leverage_error(e, c.cur, c.want));
            }
        }
        let mut order_bodies = order_bodies.iter();
        let mut out = Vec::with_capacity(prepared.len());
        for p in &prepared {
            out.push(match p {
                Err(e) => Err(e.clone()),
                Ok(p) => {
                    let body = order_bodies
                        .next()
                        .expect("one signed body per ready order");
                    match refused.get(p.symbol.as_str()) {
                        Some(e) => Err(e.clone()),
                        None => self.post_signed(&p.order, body, ts).await,
                    }
                }
            });
        }
        out
    }

    async fn send_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<Value> {
        let account = self.account_for(signer);
        let prepared = self.prepare(req, &account, &mut None).await;
        self.send_batch(vec![prepared], account, signer)
            .await
            .remove(0)
    }

    /// Turns a send outcome into the order's state. Retries after `Unknown` must reuse the same
    /// `client_id`: the venue refuses a duplicate (code 36), answered with the existing order.
    async fn settle(
        &self,
        req: &OrderRequest,
        owner: &Pubkey,
        sent: Result<Value>,
    ) -> Result<OrderResult> {
        let order_id = match sent {
            Ok(d) => d.get("order_id").map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string())
            }),
            Err(e) if is_duplicate_cloid(&e) => {
                return match self.lookup(owner, &req.client_id).await {
                    Ok(Some(r)) => Ok(r),
                    _ => Err(Error::Unknown(format!(
                        "client id already used, order not visible yet: {e}"
                    ))),
                };
            }
            Err(Error::Unknown(why)) => {
                // Maybe delivered. Look the cloid up; never resubmit.
                for wait in [500, 1500, 3000] {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    if let Ok(Some(r)) = self.lookup(owner, &req.client_id).await {
                        return Ok(r);
                    }
                }
                return Err(Error::Unknown(why));
            }
            Err(e) => return Err(e),
        };
        // Accepted ≠ filled. Market/GTC/IOC have a ~200ms speed bump before they hit the book.
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if let Ok(Some(r)) = self.lookup(owner, &req.client_id).await {
                return Ok(r);
            }
        }
        Ok(OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: order_id,
            status: OrderStatus::Pending,
            filled_size: 0.0,
            avg_price: None,
            tx_signature: None,
            message: Some("accepted; not yet visible in order history".into()),
        })
    }

    async fn lookup(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let acct = owner.to_string();
        let open = self
            .rest
            .get("/orders", &[("account", acct.clone())])
            .await?;
        if let Some(r) = parse::open_order(&open, client_id) {
            return Ok(Some(r));
        }
        // Newest first; a just-sent order is on the first page. Two pages bound the credit cost (9 each).
        let mut cursor: Option<String> = None;
        for _ in 0..2 {
            let mut q = vec![("account", acct.clone()), ("limit", "100".to_string())];
            if let Some(c) = &cursor {
                q.push(("cursor", c.clone()));
            }
            let env = self.rest.get_envelope("/orders/history", &q).await?;
            let next = env
                .get("next_cursor")
                .and_then(Value::as_str)
                .map(str::to_string);
            let more = env
                .get("has_more")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(r) = parse::history_order(&rest::data(env), client_id) {
                return Ok(Some(r));
            }
            if !more || next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
        Ok(None)
    }
}

/// An order op ready to sign, plus the leverage change it depends on.
struct Prepared {
    order: Built,
    symbol: String,
    want_leverage: Option<u32>,
    leverage: Option<LeverageChange>,
    reduce_only: bool,
}

struct LeverageChange {
    op: Built,
    cur: u32,
    want: u32,
}

/// One leverage per symbol in a batch: repeats of the same change are dropped, and an order
/// asking for a different leverage than an earlier one on its symbol is refused unsent.
fn one_leverage_per_symbol(prepared: &mut [Result<Prepared>]) {
    let mut seen: HashMap<String, u32> = HashMap::new();
    for slot in prepared.iter_mut() {
        let Ok(p) = slot else { continue };
        let Some(want) = p.want_leverage else {
            continue;
        };
        match seen.get(&p.symbol) {
            None => {
                seen.insert(p.symbol.clone(), want);
            }
            Some(&first) if first == want => p.leverage = None,
            Some(&first) => {
                let e = Error::Rejected {
                    code: "local_leverage".into(),
                    message: format!(
                        "{want}x conflicts with {first}x on {} in the same batch, order not sent",
                        p.symbol
                    ),
                };
                *slot = Err(e);
            }
        }
    }
}

/// Venue code 36 DUPLICATE_CLIENT_ORDER_ID: the id was already used, i.e. an earlier send landed.
fn is_duplicate_cloid(e: &Error) -> bool {
    matches!(e, Error::Rejected { code, .. } if code == "36")
}

/// A failed leverage change means the order was never sent; never let it look like an order `Unknown`.
fn leverage_error(e: Error, cur: u32, want: u32) -> Error {
    let what = format!("leverage {cur}x → {want}x");
    match e {
        Error::Rejected { code, message } => Error::Rejected {
            code,
            message: format!("{what} refused, order not sent: {message}"),
        },
        Error::Unknown(m) => Error::Other(format!(
            "{what} outcome unknown (check settings), order not sent: {m}"
        )),
        e => e,
    }
}

#[async_trait]
impl Venue for Pacifica {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }

    fn records_problem(&self) -> Option<String> {
        self.intents.problem()
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        let list = self.load_markets().await?;
        // Fees are extra: a failed lookup leaves costs unknown instead of failing the list.
        let fees = match self.rest.get("/info/fees", &[]).await {
            Ok(v) => parse::base_fees(&v),
            Err(e) => {
                tracing::debug!(%e, "pacifica fees unavailable");
                None
            }
        };
        Ok(list
            .iter()
            .map(|m| Market {
                costs: fees.map(|f| m.costs(f)),
                ..m.to_model()
            })
            .collect())
    }

    async fn tickers(&self) -> Result<Vec<Ticker>> {
        if self.markets.read().await.1.is_none() {
            self.load_markets().await?;
        }
        let prices = self.rest.get("/info/prices", &[]).await?;
        let perps = self.markets.read().await;
        Ok(prices
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r.get("symbol")
                    .and_then(Value::as_str)
                    .is_some_and(|s| perps.0.contains_key(s))
            })
            .filter_map(parse::ticker)
            .collect())
    }

    async fn book(&self, symbol: &str) -> Result<Book> {
        parse::book(
            &self
                .rest
                .get("/book", &[("symbol", symbol.to_string())])
                .await?,
        )
    }

    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        if interval == "1s" {
            return Err(Error::Rejected {
                code: "unsupported".into(),
                message: "Pacifica has no 1s candles".into(),
            });
        }
        let Some(step) = interval_secs(interval) else {
            return Err(Error::Rejected {
                code: "local_interval".into(),
                message: format!("interval {interval} unsupported"),
            });
        };
        let mut bars = vec![];
        for (a, b) in desk_model::candles::windows(from, to, step, KLINE_MAX) {
            let q = [
                ("symbol", symbol.to_string()),
                ("interval", interval.to_string()),
                ("start_time", (a * 1000).to_string()),
                ("end_time", (b * 1000).to_string()),
            ];
            bars.extend(parse::candles(&self.rest.get("/kline", &q).await?)?);
        }
        let bars = desk_model::candles::dedup(bars);
        // Pacifica only emits a bar when something traded: thin markets come back full of holes.
        Ok(fill_gaps(bars, step, to.min(rest::local_ms() / 1000)))
    }

    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        Ok(self.account_state(owner).await?.snapshot())
    }

    async fn fills(&self, owner: &Pubkey) -> Result<Vec<Fill>> {
        let q = [("account", owner.to_string()), ("limit", "100".to_string())];
        parse::fills(&self.rest.get("/trades/history", &q).await?)
    }

    async fn fills_since(&self, owner: &Pubkey, since: i64) -> Result<FillHistory> {
        let parse = |page: &Value, since| {
            let mut fills = parse::fills(page)?;
            fills.retain(|f| f.at >= since);
            Ok(fills)
        };
        let (fills, cut) = self.pages("/trades/history", owner, since, parse).await?;
        Ok(FillHistory {
            fills,
            // more fills may share the oldest one's time
            complete_from: cut.map_or(since, |t| t + 1),
        })
    }

    /// Hourly settlements. The endpoint ignores time filters and pages newest first: follow
    /// `next_cursor` until a page reaches `from` (or history ends).
    async fn funding_history(&self, symbol: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        let mut out = vec![];
        let mut cursor: Option<String> = None;
        for _ in 0..FUNDING_MAX_PAGES {
            let mut q = vec![
                ("symbol", symbol.to_string()),
                ("limit", FUNDING_PAGE.to_string()),
            ];
            q.extend(cursor.take().map(|c| ("cursor", c)));
            let page = self.rest.get_envelope("/funding_rate/history", &q).await?;
            let rows = parse::funding_history(&page["data"], i64::MIN, i64::MAX)?;
            let oldest = rows.first().map(|r| r.time);
            out.extend(rows.into_iter().filter(|r| (from..=to).contains(&r.time)));
            let more = page["has_more"].as_bool().unwrap_or(false);
            cursor = page["next_cursor"].as_str().map(str::to_owned);
            if !more || cursor.is_none() || oldest.is_none_or(|t| t <= from) {
                break;
            }
        }
        out.sort_by_key(|r| r.time);
        out.dedup_by_key(|r| r.time);
        Ok(out)
    }

    async fn funding_payments(&self, owner: &Pubkey, since: i64) -> Result<Vec<FundingPayment>> {
        self.history("/funding/history", owner, since, parse::funding_payments)
            .await
    }

    async fn transfers(&self, owner: &Pubkey, since: i64) -> Result<Vec<Transfer>> {
        self.history("/account/balance/history", owner, since, parse::transfers)
            .await
    }

    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        ws::run(self, subs, tx).await
    }

    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        let owner = self.account_for(signer);
        let sent = self.send_order(req, signer).await;
        self.settle(req, &owner, sent).await
    }

    /// One Touch ID for the whole batch; each order is still its own create op and result.
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let owner = self.account_for(signer);
        let mut settings = None;
        let mut prepared = Vec::with_capacity(reqs.len());
        for req in reqs {
            prepared.push(self.prepare(req, &owner, &mut settings).await);
        }
        let sent = self.send_batch(prepared, owner, signer).await;
        futures_util::future::join_all(
            reqs.iter()
                .zip(sent)
                .map(|(req, s)| self.settle(req, &owner, s)),
        )
        .await
    }

    async fn cancel_order(
        &self,
        symbol: &str,
        venue_order_id: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let account = self.account_for(signer);
        let is_trigger = self.is_trigger_order(&account, venue_order_id).await;
        let op = order::build_cancel(symbol, venue_order_id, is_trigger)?;
        self.signed_post(op, account, signer, SignPurpose::Trade, Prio::Critical)
            .await?;
        Ok(())
    }

    async fn on_book(
        &self,
        owner: &Pubkey,
        _symbol: &str,
        venue_order_id: &str,
    ) -> Result<Option<OnBook>> {
        let acct = owner.to_string();
        let open = (self.rest)
            .get("/orders", &[("account", acct.clone())])
            .await?;
        if let Some(o) = parse::on_book(&open, venue_order_id)? {
            return Ok(Some(o));
        }
        let q = [("account", acct), ("limit", "100".to_string())];
        parse::on_book(&self.rest.get("/orders/history", &q).await?, venue_order_id)
    }

    /// Post-only orders without exits: the venue makes every edited order post-only, and its docs
    /// don't say that a take-profit / stop-loss comes along.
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
        let account = self.account_for(signer);
        let m = self.meta(&req.symbol).await?;
        let op = order::build_edit(req, &m, venue_order_id)?;
        let answer = self
            .signed_post(op, account, signer, SignPurpose::Trade, Prio::Write)
            .await?;
        let id = (answer.get("order_id").map(parse::id_string))
            .ok_or_else(|| Error::Unknown("the edit answer names no order".into()))?;
        let mut out = OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: Some(id.clone()),
            status: OrderStatus::Pending,
            filled_size: 0.0,
            avg_price: None,
            tx_signature: None,
            message: Some("accepted; not yet visible in order history".into()),
        };
        // Accepted isn't resting: a post-only price that crosses is refused a moment later. The
        // new order keeps the old client id, so only its own id finds it.
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let Ok(Some(now)) = self.on_book(&account, &req.symbol, &id).await else {
                continue;
            };
            out.message = None;
            if now.is_open {
                out.status = OrderStatus::Open;
            } else if now.left.is_zero() {
                out.status = OrderStatus::Filled;
                out.filled_size = match &req.size {
                    desk_model::Size::Base(b) => (*b).try_into().unwrap_or_default(),
                    desk_model::Size::Usd(_) => 0.0,
                };
            } else {
                out.status = OrderStatus::Rejected;
                out.message = Some("the venue didn't keep it at the new price".into());
            }
            break;
        }
        Ok(Some(out))
    }

    async fn set_position_tpsl(
        &self,
        symbol: &str,
        position_side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
        signer: &dyn Signer,
    ) -> Result<()> {
        let m = self.meta(symbol).await?;
        let op = order::build_position_tpsl(
            &m,
            position_side,
            take_profit,
            stop_loss,
            self.cfg.builder_code.as_deref(),
        )?;
        let account = self.account_for(signer);
        self.signed_post(op, account, signer, SignPurpose::Trade, Prio::Critical)
            .await?;
        Ok(())
    }

    /// Order by order, under one signature prompt: the docs don't say whether the venue's own
    /// cancel-all would take a position's TP/SL too.
    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        let account = self.account_for(signer);
        let q = [("account", account.to_string())];
        let ops = parse::orders_rest(&self.rest.get("/orders", &q).await?)?
            .iter()
            .filter(|o| !o.is_protective() && symbol.is_none_or(|s| s == o.symbol))
            .map(|o| order::build_cancel(&o.symbol, &o.venue_order_id, o.order_type.is_trigger()))
            .collect::<Result<Vec<_>>>()?;
        if ops.is_empty() {
            return Ok(0);
        }
        let refs: Vec<&Built> = ops.iter().collect();
        let (bodies, _) = self
            .sign_ops(&refs, account, signer, SignPurpose::Trade, Prio::Critical)
            .await?;
        let sent = ops.iter().zip(&bodies);
        let sent = sent.map(|(op, body)| self.deliver(op, body));
        let answers = futures_util::future::join_all(sent).await;
        let done = answers.iter().filter(|r| r.is_ok()).count();
        match answers.into_iter().find_map(Result::err) {
            Some(e) => Err(Error::Other(format!(
                "cancelled {done} of {} orders: {e}",
                ops.len()
            ))),
            None => Ok(done as u32),
        }
    }

    async fn leverage(&self, owner: &Pubkey, symbol: &str) -> Result<Option<u32>> {
        let m = self.meta(symbol).await?;
        let q = [("account", owner.to_string())];
        let settings = self.rest.get("/account/settings", &q).await?;
        Ok(Some(order::current_leverage(&settings, &m)))
    }

    async fn margin_mode(&self, owner: &Pubkey, symbol: &str) -> Result<Option<MarginMode>> {
        let m = self.meta(symbol).await?;
        self.mode_of(&m, owner).await.map(Some)
    }

    async fn set_margin_mode(
        &self,
        symbol: &str,
        mode: MarginMode,
        signer: &dyn Signer,
    ) -> Result<()> {
        self.change_mode(symbol, mode, signer).await
    }

    async fn move_margin(
        &self,
        symbol: &str,
        position_side: Side,
        usd: Decimal,
        signer: &dyn Signer,
    ) -> Result<()> {
        self.add_margin(symbol, position_side, usd, signer).await
    }

    /// `Ok(None)` only after this client id's signature expired (+ history lag) with no trace.
    async fn order_status(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let found = self
            .lookup(owner, client_id)
            .await
            .map_err(|e| Error::Unknown(format!("cannot check venue: {e}")))?;
        intents::verdict(found, self.intents.deadline(client_id), self.rest.now_ms())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn leverage_failure_never_looks_like_order_unknown() {
        let e = leverage_error(Error::Unknown("timeout".into()), 20, 5);
        assert!(matches!(&e, Error::Other(m) if m.contains("order not sent")));
        let e = leverage_error(
            Error::Rejected {
                code: "422".into(),
                message: "cannot lower".into(),
            },
            20,
            5,
        );
        assert!(
            matches!(&e, Error::Rejected { message, .. } if message.contains("20x → 5x") && message.contains("order not sent"))
        );
    }

    #[test]
    fn detects_duplicate_client_id() {
        let refused = |body: &str| {
            let sent = rest::parse_envelope(422, body, rest::Kind::Write, 0);
            is_duplicate_cloid(&sent.unwrap_err())
        };
        assert!(refused(r#"{"success":false,"error":"x","code":36}"#));
        assert!(refused(
            r#"{"success":false,"error":"x","code":36,"error_id":"client_order_id_used"}"#
        ));
        assert!(!refused(
            r#"{"success":false,"error":"Duplicate stop order","code":7,"error_id":"duplicate_stop"}"#
        ));
        assert!(!is_duplicate_cloid(&Error::Unknown("duplicate".into())));
    }

    /// Serves `/funding/history` pages from a local socket: page 1 without a cursor, else page 2.
    #[tokio::test]
    async fn funding_payments_follow_cursor_to_since() {
        use std::io::{BufRead, BufReader, Write};
        let row = |at: i64| json!({"symbol":"SOL","amount":"1","payout":"0.1","created_at":at});
        let pages = [
            json!({"success":true,"data":[row(500), row(400)],"next_cursor":"c1","has_more":true}),
            json!({"success":true,"data":[row(300), row(100)],"next_cursor":"c2","has_more":true}),
        ];
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let hits = std::thread::spawn(move || {
            let mut hits = 0;
            for mut c in l.incoming().flatten() {
                let mut line = String::new();
                BufReader::new(&c).read_line(&mut line).unwrap();
                let body = pages[usize::from(line.contains("cursor=c1"))].to_string();
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
                write!(c, "{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                hits += 1;
                if line.contains("cursor=c1") {
                    return hits;
                }
            }
            hits
        });
        let p = Pacifica::new(Config {
            rest_url: url,
            ..Config::default()
        });
        let got = p.funding_payments(&Pubkey([1; 32]), 200).await.unwrap();
        assert_eq!(
            got.iter().map(|r| r.at).collect::<Vec<_>>(),
            [500, 400, 300]
        );
        assert_eq!(hits.join().unwrap(), 2, "stops once a page reaches since");
    }

    #[tokio::test]
    async fn fills_page_back_to_since_and_a_bad_row_is_an_error() {
        let row = |id: i64, at: i64| {
            json!({"history_id":id,"symbol":"SOL","amount":"1","entry_price":"140","fee":"0.1",
                "pnl":"1","side":"close_long","created_at":at})
        };
        let page =
            |rows: Value| json!({"success":true,"data":rows,"next_cursor":"c","has_more":true});
        let pages = [
            page(json!([row(5, 500), row(4, 400)])),
            page(json!([row(3, 300), row(2, 100)])),
        ];
        let (p, _) = fake(&[("/trades/history", &pages)]).await;
        let h = p.fills_since(&Pubkey([1; 32]), 200).await.unwrap();
        let ids: Vec<_> = h.fills.iter().map(|f| f.id.as_str()).collect();
        assert_eq!((ids, h.complete_from), (vec!["5", "4", "3"], 200));

        // never ends: what was not reached is said
        let (p, _) = fake(&[("/trades/history", &pages[..1])]).await;
        let h = p.fills_since(&Pubkey([1; 32]), 0).await.unwrap();
        assert_eq!(h.complete_from, 401);
        let bad = [page(json!([{"history_id": 9}]))];
        let (p, _) = fake(&[("/trades/history", &bad)]).await;
        assert!(p.fills_since(&Pubkey([1; 32]), 0).await.is_err());
    }

    /// Answers by path (each queue's last one repeats) and records what was posted.
    pub(crate) async fn fake(
        answers: &[(&'static str, &[Value])],
    ) -> (
        Pacifica,
        std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let mut answers: HashMap<_, _> = answers.iter().map(|(p, a)| (*p, a.to_vec())).collect();
        let sent: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log = sent.clone();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let mut buf = vec![];
                let (path, body) = loop {
                    let mut chunk = [0; 4096];
                    let n = c.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let lower = head.to_lowercase();
                    let len = lower.split("content-length: ").nth(1);
                    let len = len.and_then(|r| r.lines().next()?.parse().ok());
                    if body.len() >= len.unwrap_or(0) {
                        let target = head.split(' ').nth(1).unwrap();
                        let path = target.split('?').next().unwrap().to_owned();
                        break (path, body.to_owned());
                    }
                };
                if let Ok(body) = serde_json::from_str(&body) {
                    log.lock().unwrap().push((path.clone(), body));
                }
                let q = answers.get_mut(path.as_str()).expect("scripted path");
                let a = if q.len() > 1 {
                    q.remove(0)
                } else {
                    q[0].clone()
                };
                let a = a.to_string();
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
                let out = format!("{head}\r\nContent-Length: {}\r\n\r\n{a}", a.len());
                c.write_all(out.as_bytes()).await.unwrap();
            }
        });
        let p = Pacifica::new(Config {
            rest_url: url,
            ..Config::default()
        });
        (p, sent)
    }

    pub(crate) fn ok(data: Value) -> Value {
        json!({"success": true, "data": data})
    }

    /// The stream only sends changes: an order whose end was missed must not stay forever.
    #[tokio::test]
    async fn open_orders_are_read_again() {
        let row = json!({"order_id":1,"symbol":"SOL","side":"ask","initial_amount":"1"});
        let (mut p, _) = fake(&[
            ("/account", &[ok(json!({}))]),
            ("/positions", &[ok(json!([]))]),
            ("/info", &[ok(json!([]))]),
            ("/info/prices", &[ok(json!([]))]),
            ("/account/settings", &[ok(json!({}))]),
            ("/orders", &[ok(json!([row])), ok(json!([]))]),
        ])
        .await;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        p.cfg.ws_url = format!("ws://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            let (c, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(c).await.unwrap();
            while futures_util::StreamExt::next(&mut ws).await.is_some() {}
        });
        let owner = Pubkey([1; 32]);
        let (_subs, rx) = watch::channel(vec![Subscription::Account { owner }]);
        let (tx, mut events) = mpsc::channel(64);
        tokio::spawn(async move { p.run(rx, tx).await });
        let mut open = vec![];
        while open.len() < 2 {
            let e = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
            if let Some(Event::Account(a)) = e.expect("orders not read again") {
                open.push(a.open_orders.len());
            }
        }
        assert_eq!(open, [1, 0]);
    }

    #[tokio::test]
    async fn cancel_all_keeps_exits_and_reports_refusals() {
        let row = |id: u64, kind: &str, reduce: bool| {
            json!({"order_id":id,"symbol":"SOL","side":"ask","price":"1","initial_amount":"1",
                   "filled_amount":"0","cancelled_amount":"0","stop_price":"100","order_type":kind,
                   "reduce_only":reduce})
        };
        let orders = ok(json!([
            row(1, "limit", false),
            row(2, "stop_loss_market", true),
            row(3, "stop_market", false),
            row(4, "take_profit_limit", true),
            row(5, "stop_market", true)
        ]));
        let refused = json!({"success": false, "error": "Too busy", "code": 9});
        let (p, sent) = fake(&[
            ("/orders", &[orders]),
            ("/orders/cancel", &[ok(json!({})), refused]),
            ("/orders/stop/cancel", &[ok(json!({}))]),
        ])
        .await;
        let s = PromptCounter(canonical::tests::FakeSigner::main(), Default::default());
        assert_eq!(p.cancel_all(None, &s).await.unwrap(), 2);
        assert_eq!(*s.1.lock().unwrap(), vec![2], "one prompt");
        let mut ids: Vec<_> = (sent.lock().unwrap().iter())
            .map(|(path, b)| (path.clone(), b["order_id"].as_u64().unwrap()))
            .collect();
        ids.sort();
        let want = [("/orders/cancel", 1), ("/orders/stop/cancel", 3)];
        assert_eq!(ids, want.map(|(p, n)| (p.to_owned(), n)));
        let e = p.cancel_all(None, &s).await.unwrap_err().to_string();
        assert!(e.contains("1 of 2") && e.contains("Too busy"), "{e}");
    }

    /// The answer to an edit isn't its outcome: a crossing price is refused a moment later.
    #[tokio::test]
    async fn an_edit_is_followed_to_the_book() {
        const ID: &str = "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a61";
        let info = json!([{"symbol":"SOL","tick_size":"0.01","lot_size":"0.01","min_order_size":"10",
            "max_order_size":"100000","max_leverage":20,"min_tick":"0.01","max_tick":"100000"}]);
        let old = json!({"order_id":7,"symbol":"SOL","side":"bid","initial_amount":"2","filled_amount":"0.5"});
        let new = json!({"order_id":8,"symbol":"SOL","side":"bid","initial_amount":"1","filled_amount":"0"});
        let refused = json!({"order_id":8,"symbol":"SOL","side":"bid","amount":"1","filled_amount":"0",
            "order_status":"rejected"});
        let (p, sent) = fake(&[
            ("/info", &[ok(info)]),
            (
                "/orders",
                &[ok(json!([old])), ok(json!([new])), ok(json!([]))],
            ),
            ("/orders/history", &[ok(json!([refused]))]),
            ("/orders/edit", &[json!({"order_id": 8})]),
        ])
        .await;
        let s = canonical::tests::FakeSigner::main();
        let now = p
            .on_book(&Pubkey([1; 32]), "SOL", "7")
            .await
            .unwrap()
            .unwrap();
        assert_eq!((now.is_open, now.left), (true, Decimal::new(15, 1)));
        let mut req = limit_req(ID, 60);
        assert_eq!(p.move_order("7", &req, &s).await.unwrap(), None, "GTC");
        req.kind = OrderKind::Limit {
            price: Decimal::from(60),
            tif: TimeInForce::PostOnly,
        };
        let r = p.move_order("7", &req, &s).await.unwrap().unwrap();
        assert_eq!(
            (r.status, r.venue_order_id.as_deref()),
            (OrderStatus::Open, Some("8"))
        );
        let r = p.move_order("7", &req, &s).await.unwrap().unwrap();
        assert_eq!(r.status, OrderStatus::Rejected);
        let (path, body) = sent.lock().unwrap()[0].clone();
        assert_eq!(path, "/orders/edit");
        assert_eq!(
            (&body["order_id"], &body["price"], &body["amount"]),
            (&json!(7), &json!("60"), &json!("1"))
        );
        assert!(body.get("client_order_id").is_none() && body.get("side").is_none());
    }

    /// Pacifica refuses to lower leverage on an open position, which used to block closing it.
    #[tokio::test]
    async fn a_close_never_touches_leverage() {
        let settings = ok(json!({"margin_settings":[{"symbol":"SOL","leverage":7}]}));
        let (p, _) = fake(&[("/account/settings", &[settings])]).await;
        let m = sol_meta();
        *p.markets.write().await = (
            HashMap::from([(m.symbol.clone(), m)]),
            Some(std::time::Instant::now()),
        );
        let mut req = limit_req("00000000-0000-0000-0000-00000000000a", 100);
        let me = Pubkey([1; 32]);
        let open = p.prepare(&req, &me, &mut None).await.unwrap();
        assert!(open.leverage.is_some());
        req.reduce_only = true;
        let close = p.prepare(&req, &me, &mut None).await.unwrap();
        assert!(close.leverage.is_none() && close.want_leverage.is_none());
        assert_eq!(p.leverage(&me, "SOL").await.unwrap(), Some(7));
    }

    #[tokio::test]
    async fn hilo_cached_and_filled() {
        let p = Pacifica::new(Config {
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let want = ["SOL".to_string()];
        assert_eq!(p.hilo.stale(&want).as_deref(), Some("SOL"));
        // Failed fetch cached: no hammering until HILO_EVERY.
        assert!(p.refresh_hilo("SOL".into()).await.is_err());
        assert_eq!(p.hilo.stale(&want), None);
        let bar = parse::candles(&json!([{"t":1,"o":"100","h":"120","l":"90","c":"105","v":"1"}]))
            .unwrap();
        p.hilo.put("SOL".into(), Some(&bar));
        let mut t =
            parse::ticker(&json!({"symbol":"SOL","mark":"125","yesterday_price":"100"})).unwrap();
        p.fill_hilo(&mut t);
        assert_eq!((t.high24h, t.low24h), (Some(125.0), Some(90.0)));
    }

    #[tokio::test]
    async fn candles_reject_1s() {
        let p = Pacifica::new(Config {
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let e = p.candles("SOL", "1s", 0, 60).await.unwrap_err();
        assert!(
            matches!(&e, Error::Rejected { code, .. } if code == "unsupported"),
            "{e:?}"
        );
    }

    pub(crate) fn sol_meta() -> MarketMeta {
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        MarketMeta {
            symbol: "SOL".into(),
            tick: d("0.01"),
            min_tick: d("0"),
            max_tick: d("1000000"),
            lot: d("0.01"),
            max_leverage: 20,
            min_order_usd: d("10"),
            max_order_usd: d("1000000"),
            isolated_only: false,
        }
    }

    fn limit_req(cloid: &str, price: i64) -> OrderRequest {
        OrderRequest {
            client_id: cloid.into(),
            symbol: "SOL".into(),
            side: desk_model::OrderSide::Buy,
            outcome: None,
            kind: OrderKind::Limit {
                price: Decimal::from(price),
                tif: desk_model::TimeInForce::Gtc,
            },
            size: desk_model::Size::Base(Decimal::ONE),
            reduce_only: false,
            leverage: Some(5),
            take_profit: None,
            stop_loss: None,
        }
    }

    fn prepared(cloid: &str, want: u32) -> Result<Prepared> {
        let m = sol_meta();
        let settings = json!({"margin_settings":[{"symbol":"SOL","leverage":"20"}]});
        Ok(Prepared {
            order: order::build(&limit_req(cloid, 100), &m, Decimal::ZERO, None)?,
            symbol: m.symbol.clone(),
            want_leverage: Some(want),
            leverage: order::build_leverage(&m, want, &settings)?.map(|(op, cur)| LeverageChange {
                op,
                cur,
                want,
            }),
            reduce_only: false,
        })
    }

    #[test]
    fn batch_sends_one_leverage_change_per_symbol() {
        let mut ps = vec![
            prepared("00000000-0000-0000-0000-000000000001", 5),
            prepared("00000000-0000-0000-0000-000000000002", 5),
            prepared("00000000-0000-0000-0000-000000000003", 10),
        ];
        one_leverage_per_symbol(&mut ps);
        assert!(ps[0].as_ref().unwrap().leverage.is_some());
        assert!(ps[1].as_ref().unwrap().leverage.is_none());
        assert!(matches!(&ps[2], Err(Error::Rejected { code, .. }) if code == "local_leverage"));
    }

    /// Counts Touch ID prompts (`sign_many` calls) and messages signed.
    struct PromptCounter(canonical::tests::FakeSigner, std::sync::Mutex<Vec<usize>>);

    #[async_trait]
    impl Signer for PromptCounter {
        fn pubkey(&self) -> Pubkey {
            self.0.pubkey()
        }
        async fn sign(&self, m: &[u8], p: SignPurpose) -> Result<desk_model::Signature> {
            self.0.sign(m, p).await
        }
        async fn sign_many(
            &self,
            ms: &[Vec<u8>],
            p: SignPurpose,
        ) -> Result<Vec<desk_model::Signature>> {
            self.1.lock().unwrap().push(ms.len());
            self.0.sign_many(ms, p).await
        }
    }

    /// Scale orders: every op signed under one prompt, each order still posted (send record per id).
    #[tokio::test]
    async fn batch_signs_once_and_keeps_order() {
        let p = Pacifica::new(Config {
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let s = PromptCounter(canonical::tests::FakeSigner::main(), Default::default());
        let (a, b) = (
            "00000000-0000-0000-0000-00000000000a",
            "00000000-0000-0000-0000-00000000000b",
        );
        let local = Error::Rejected {
            code: "local_size".into(),
            message: "x".into(),
        };
        let mut first = prepared(a, 20).unwrap();
        first.leverage = None;
        let mut third = prepared(b, 20).unwrap();
        third.leverage = None;
        let out = p
            .send_batch(vec![Ok(first), Err(local), Ok(third)], s.pubkey(), &s)
            .await;
        assert_eq!(*s.1.lock().unwrap(), vec![2]);
        assert_eq!(out.len(), 3);
        assert!(matches!(&out[1], Err(Error::Rejected { code, .. }) if code == "local_size"));
        assert!(out[0].is_err() && out[2].is_err(), "nothing listens on :9");
        assert!(p.intents.deadline(a).is_some() && p.intents.deadline(b).is_some());
    }

    /// The send record is written before the POST, so even a request that never answers is covered.
    #[tokio::test]
    async fn records_intent_before_send() {
        use canonical::tests::FakeSigner;
        let p = Pacifica::new(Config {
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let cid = "12345678-1234-1234-1234-123456789abc";
        let mut d = Map::new();
        d.insert("client_order_id".into(), cid.into());
        let op = Built {
            path: "/orders/create",
            op: "create_order",
            data: d,
        };
        let main = FakeSigner::main();
        assert!(
            p.signed_post(op, main.pubkey(), &main, SignPurpose::Trade, Prio::Write)
                .await
                .is_err()
        );
        let dl = p.intents.deadline(cid).expect("recorded");
        assert!((dl - p.rest.now_ms() - EXPIRY_MS).abs() < 5_000);
        // Still inside the window: never "not found".
        assert!(matches!(
            intents::verdict(None, Some(dl), p.rest.now_ms()),
            Err(Error::Unknown(_))
        ));
    }
}

#[cfg(test)]
mod live {
    //! Read-only mainnet probes: `cargo test -p desk-pacifica -- --ignored`.
    use super::*;

    /// Public leaderboard wallet with an open account and positions (2026-12-07).
    const PUBLIC: &str = "DbB3TxHkGEA5jLY7DCbxbQWRNVrteUbHBhYwAgwL5TJh";

    fn p() -> Pacifica {
        Pacifica::new(Config::default())
    }

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn markets_and_tickers() {
        let v = p();
        let m = v.markets().await.unwrap();
        let sol = m.iter().find(|m| m.symbol == "SOL").expect("SOL perp");
        assert_eq!(sol.tick, 0.01);
        assert!(!m.iter().any(|m| m.symbol.contains("-USDC")), "spot leaked");
        let t = v.tickers().await.unwrap();
        assert!(
            t.iter()
                .any(|t| t.market_id == "pacifica:SOL" && t.last > 0.0 && t.funding_long.is_some())
        );
        assert!(v.open_interest_usd().await.unwrap()["BTC"] > 0.0);
        let now = rest::local_ms();
        let f = v
            .funding_history("SOL", now - 24 * 3_600_000, now)
            .await
            .unwrap();
        assert!(
            (20..=25).contains(&f.len()),
            "a day of hourly rates: {}",
            f.len()
        );
    }

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn book_and_candles() {
        let v = p();
        let b = v.book("SOL").await.unwrap();
        assert!(!b.bids.is_empty() && !b.asks.is_empty());
        assert!(b.bids[0].price < b.asks[0].price);
        let to = rest::local_ms() / 1000;
        let c = v.candles("SOL", "1h", to - 6 * 3600, to).await.unwrap();
        assert!(c.len() >= 5, "{}", c.len());
        assert!(c.windows(2).all(|w| w[0].time < w[1].time));
    }

    /// Over the 4000-bar `/kline` cap, and funding beyond one 1000-row page.
    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn long_history() {
        let v = p();
        let to = rest::local_ms() / 1000 / 3600 * 3600 - 3600;
        let c = v.candles("BTC", "1h", to - 5000 * 3600, to).await.unwrap();
        assert!(c.len() > 4_500, "{}", c.len());
        assert!(c.windows(2).all(|w| w[1].time - w[0].time == 3600));
        let now = rest::local_ms();
        let f = v
            .funding_history("BTC", now - 100 * 86_400_000, now)
            .await
            .unwrap();
        println!("pacifica BTC {} bars, {} funding rows", c.len(), f.len());
        assert!(
            (2_350..=2_410).contains(&f.len()),
            "100 days hourly: {}",
            f.len()
        );
        assert!(f.windows(2).all(|w| w[1].time > w[0].time));
    }

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn account_reads() {
        let v = p();
        let a = v
            .account(&Pubkey::from_base58(PUBLIC).unwrap())
            .await
            .unwrap();
        assert!(a.equity_usd > 0.0);
        assert!(a.positions.iter().all(|p| p.size > 0.0 && p.mark > 0.0));
        let none = v
            .account(&Pubkey::from_base58("11111111111111111111111111111111").unwrap())
            .await;
        assert!(matches!(none, Err(Error::NotOnboarded)), "{none:?}");
        // Never sent by us → no send record → can't prove dead → Unknown, never Ok(None).
        let missing = v
            .order_status(
                &Pubkey::from_base58(PUBLIC).unwrap(),
                "00000000-0000-0000-0000-000000000000",
            )
            .await;
        assert!(matches!(missing, Err(Error::Unknown(_))), "{missing:?}");
        // Public wallet has a past withdraw in its balance history.
        let w = v
            .recent_withdrawals(&Pubkey::from_base58(PUBLIC).unwrap(), 0)
            .await
            .unwrap();
        assert!(w.iter().all(|w| w.amount > Decimal::ZERO));
    }

    /// Public leaderboard wallet holding a take_profit_market order on a short (2026-12-08).
    const WITH_TPSL: &str = "ADrHFm9418oZcBAvaqdtnfkRCh8B2vThAe1eAdyhvxDM";

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn trigger_rows_reach_positions() {
        let a = p()
            .account(&Pubkey::from_base58(WITH_TPSL).unwrap())
            .await
            .unwrap();
        let triggers: Vec<_> = a
            .open_orders
            .iter()
            .filter(|o| o.order_type.is_trigger())
            .collect();
        assert!(
            !triggers.is_empty(),
            "wallet no longer has a TP/SL: pick another"
        );
        assert!(triggers.iter().all(|o| o.trigger_price.is_some()));
        let shown: Vec<f64> = a
            .positions
            .iter()
            .flat_map(|p| [p.take_profit, p.stop_loss])
            .flatten()
            .collect();
        assert!(
            triggers
                .iter()
                .any(|o| shown.contains(&o.trigger_price.unwrap())),
            "{triggers:?} vs {:?}",
            a.positions
        );
    }

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn fills_read() {
        let f = p()
            .fills(&Pubkey::from_base58(PUBLIC).unwrap())
            .await
            .unwrap();
        assert!(f.iter().all(|f| f.price > 0.0 && f.size > 0.0));
    }

    #[tokio::test]
    #[ignore = "live mainnet"]
    async fn ws_book_snapshot() {
        let v = p();
        let (stx, srx) = watch::channel(vec![Subscription::Book {
            symbol: "SOL".into(),
        }]);
        let (tx, mut rx) = mpsc::channel(64);
        let run = tokio::spawn(async move { v.run(srx, tx).await });
        let got = tokio::time::timeout(Duration::from_secs(15), async {
            while let Some(e) = rx.recv().await {
                if let Event::Book { market_id, book } = e {
                    return (market_id, book);
                }
            }
            panic!("closed");
        })
        .await
        .expect("book within 15s");
        assert_eq!(got.0, "pacifica:SOL");
        assert_eq!(got.1.bids.len(), 10);
        drop(stx);
        drop(rx);
        let _ = tokio::time::timeout(Duration::from_secs(5), run).await;
    }
}
