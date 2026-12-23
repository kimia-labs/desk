//! Jupiter Prediction venue (Polymarket-sourced, **custodial**: positions are Jupiter program
//! records backed by keeper-held Polymarket shares). Spec: vault `Research/Jupiter Prediction
//! Deep Check.md`.
//!
//! - Reads: REST polling only (no WS/SSE exists). One shared, priority-scheduled request budget.
//! - Orders: market only. Buys sized in USD (min $5), sells in shares. Jupiter returns a v0 tx
//!   pre-signed by its co-signer; we verify it, simulate it, sign ONLY the user's slot, then
//!   `/execute`. Landing creates a pending order; a keeper fills it later. No cancel exists.

mod api;
mod data;
mod http;
mod poll;
mod rpc;
mod track;
pub mod tx;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Decimal, Error, Event, Market, OpenOrder, OpenOrderType, OrderKind, OrderRequest,
    OrderResult, OrderSide, OrderStatus, PredictionEvent, Pubkey, Result, Side, SignPurpose,
    Signer, Size, Subscription, Ticker, Venue, VenueAccount, VenueId, VenueStatus,
};
use rust_decimal::RoundingStrategy::ToZero;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use api::{Built, ParsedEvent, s};
pub use api::{PendingOrder, PredictPosition, gamma_id};
pub use data::{PROTOCOL_FEE_RATE, fees};
use http::{Http, Prio, now_ms};
use rpc::{Rpc, TokenState};
use track::{Track, Tracks};
use tx::Tx;

pub const DEFAULT_BASE_URL: &str = "https://api.jup.ag/prediction/v1";
pub const USDC_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
pub const JUPUSD_MINT: &str = "JuprjznTrTSp2UFa3ZBUFgwdAmtZCq4MQCwysN55USD";
/// API rejects smaller buys with `create_order_failed`; checked locally first.
pub const MIN_BUY_USD: Decimal = Decimal::from_parts(5, 0, 0, false, 0);

/// Buys pay position (~0.0017) + order (~0.0027, refunded) + ATAs (~0.002 each) rent + fee.
/// The API pre-checks USDC (`INSUFFICIENT_FUNDS`) but not SOL, so SOL is checked here.
const MIN_LAMPORTS_BUY: u64 = 10_000_000;
const MIN_LAMPORTS_OTHER: u64 = 3_000_000;
/// Simulation guard: a Jupiter tx may never take more SOL than this from the user.
const MAX_LAMPORTS_OUT: u64 = 20_000_000;
/// Treat the blockhash as expired this many blocks before `lastValidBlockHeight`.
const EXPIRY_MARGIN: u64 = 10;
const EVENT_PAGE: usize = 100; // API max range
// ponytail: top 300 events by volume; page further (or add search) if users miss markets.
const EVENT_PAGES: usize = 3;

#[derive(Debug, Clone)]
pub struct Config {
    pub base_url: String,
    /// Optional; sent as `x-api-key`. Keyless is the normal case (calls come from the user's IP).
    pub api_key: Option<String>,
    /// Solana RPC (Helius) for balance checks, simulation, block height, claim sends.
    pub rpc_url: String,
    /// Override the request budget. Default: 0.5 rps keyless (documented 30 rpm), 1 rps keyed (Free).
    pub max_rps: Option<f64>,
    /// App-data dir where order records are persisted before every send (so `order_status`
    /// survives restarts). `None` = memory only.
    pub state_dir: Option<PathBuf>,
    /// Polymarket endpoints for market data (overridable for tests).
    pub clob_url: String,
    pub gamma_url: String,
    pub ws_url: String,
}

impl Config {
    pub fn new(rpc_url: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.into(),
            api_key: None,
            rpc_url: rpc_url.into(),
            max_rps: None,
            state_dir: None,
            clob_url: desk_polymarket::CLOB_URL.into(),
            gamma_url: desk_polymarket::GAMMA_URL.into(),
            ws_url: desk_polymarket::WS_URL.into(),
        }
    }

    pub fn rps(&self) -> f64 {
        self.max_rps
            .unwrap_or(if self.api_key.is_some() { 1.0 } else { 0.5 })
    }
}

/// Limits for the pre-sign simulation guard.
struct Guard {
    max_stable_out: u64,
    min_lamports: u64,
}

enum Build {
    Order(Value),
    Claim(String),
}

type EventCache = Option<(Instant, Arc<Vec<ParsedEvent>>)>;

pub struct JupPredict {
    cfg: Config,
    http: Http,
    rpc: Rpc,
    events: std::sync::Mutex<EventCache>,
    /// Single-flight guard for event refreshes (the data lock above is never held across I/O).
    events_refresh: tokio::sync::Mutex<()>,
    tracks: Tracks,
    /// Market data (Polymarket, from this device).
    data: data::Data,
}

/// Worse first: Disconnected > Stale > Ok.
fn worst(a: Option<VenueStatus>, b: Option<VenueStatus>) -> Option<VenueStatus> {
    let rank = |s: &VenueStatus| match s {
        VenueStatus::Ok => 0,
        VenueStatus::Stale => 1,
        VenueStatus::Disconnected | VenueStatus::NeedsKey => 2,
    };
    match (a, b) {
        (Some(a), Some(b)) => Some(if rank(&a) >= rank(&b) { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// `Venue::run`: the account is polled on Jupiter (its rate budget); market data streams from
/// Polymarket. One venue status = the worse of the two.
async fn run_split(
    v: &JupPredict,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) {
    let is_account = |s: &Subscription| matches!(s, Subscription::Account { .. });
    let (acct_tx, acct_rx) = watch::channel(vec![]);
    let (mkt_tx, mkt_rx) = watch::channel(vec![]);
    let (poll_tx, mut poll_rx) = mpsc::channel::<Event>(64);
    let (data_tx, mut data_rx) = mpsc::channel::<data::Msg>(256);

    let split = async {
        loop {
            let all = subs.borrow_and_update().clone();
            let (acct, mkt): (Vec<_>, Vec<_>) = all.into_iter().partition(is_account);
            acct_tx.send_if_modified(|cur| (*cur != acct).then(|| *cur = acct).is_some());
            mkt_tx.send_if_modified(|cur| (*cur != mkt).then(|| *cur = mkt).is_some());
            tokio::select! {
                r = subs.changed() => if r.is_err() { break },
                _ = tx.closed() => break,
            }
        }
        drop((acct_tx, mkt_tx)); // ends both halves
    };
    let poll = async {
        if let Err(e) = poll::run(v, acct_rx, poll_tx).await {
            tracing::warn!("jup-predict account poll ended: {e}");
        }
    };
    let market = data::run_market(v, mkt_rx, data_tx);
    let out = tx.clone();
    // Owns both receivers: when it ends (app gone), the poll and market halves see it and stop.
    let merge = async move {
        let (mut acct, mut feed, mut shown) = (None, None, None);
        let (mut poll_done, mut data_done) = (false, false);
        while !(poll_done && data_done) {
            let ev = tokio::select! {
                e = poll_rx.recv(), if !poll_done => match e {
                    Some(Event::Status { status, .. }) => { acct = Some(status); None }
                    Some(e) => Some(e),
                    None => { poll_done = true; continue }
                },
                m = data_rx.recv(), if !data_done => match m {
                    Some(data::Msg::Feed(s)) => { feed = s; None }
                    Some(data::Msg::Event(e)) => Some(*e),
                    None => { data_done = true; continue }
                },
            };
            if let Some(e) = ev {
                if out.send(e).await.is_err() {
                    return;
                }
                continue;
            }
            let now = worst(acct, feed);
            if now != shown {
                shown = now;
                if let Some(status) = now
                    && out
                        .send(Event::Status {
                            venue: VenueId::JupiterPredict,
                            status,
                        })
                        .await
                        .is_err()
                {
                    return;
                }
            }
        }
    };
    tokio::join!(split, poll, market, merge);
}

fn rejected(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

/// See `JupPredict::guard`. `post[0]` = wallet, `post[1..]` pair with `pre`.
fn check_post_state(
    owner: &str,
    pre_lamports: u64,
    pre: &[TokenState],
    post: &[Value],
    max_stable_out: u64,
) -> Result<()> {
    let fail = |m: String| Err(rejected("tx_guard", m));
    let wallet = &post[0];
    let data_empty = match &wallet["data"] {
        Value::Null => true,
        Value::Array(a) => a.first().and_then(Value::as_str).is_some_and(str::is_empty),
        _ => false,
    };
    if wallet["owner"].as_str() != Some(tx::SYSTEM_PROGRAM) || !data_empty {
        return fail(format!(
            "tx would reassign the wallet (owner {})",
            wallet["owner"]
        ));
    }
    let sol_out = pre_lamports.saturating_sub(rpc::lamports_of(wallet));
    if sol_out > MAX_LAMPORTS_OUT {
        return fail(format!("tx would take {} SOL", sol_out as f64 / 1e9));
    }
    let mut out_by_mint: HashMap<&str, i128> = HashMap::new();
    for (before, after) in pre.iter().zip(&post[1..]) {
        let after = TokenState::parse(after); // None = closed
        if let Some(a) = &after
            && (a.owner != owner
                || a.delegate != before.delegate
                || a.delegated_amount > before.delegated_amount
                || a.close_authority != before.close_authority)
        {
            return fail(format!(
                "tx would change authority of a {} token account",
                before.mint
            ));
        }
        *out_by_mint.entry(&before.mint).or_default() +=
            before.amount as i128 - after.map_or(0, |a| a.amount) as i128;
    }
    let mut stable_out = 0i128;
    for (mint, out) in out_by_mint {
        if mint == USDC_MINT || mint == JUPUSD_MINT {
            stable_out += out;
        } else if out > 0 {
            return fail(format!("tx would take {out} raw units of mint {mint}"));
        }
    }
    if stable_out > max_stable_out as i128 {
        return fail(format!(
            "tx would take {} USD; allowed {} USD",
            stable_out as f64 / 1e6,
            max_stable_out as f64 / 1e6
        ));
    }
    Ok(())
}

impl JupPredict {
    pub fn new(cfg: Config) -> Self {
        Self {
            http: Http::new(&cfg.base_url, cfg.api_key.clone(), cfg.rps()),
            rpc: Rpc::new(&cfg.rpc_url),
            tracks: Tracks::open(cfg.state_dir.clone()),
            data: data::Data::new(&cfg.clob_url, &cfg.gamma_url, &cfg.ws_url),
            cfg,
            events: std::sync::Mutex::new(None),
            events_refresh: tokio::sync::Mutex::new(()),
        }
    }

    fn events_ttl(&self) -> Duration {
        Duration::from_secs(if self.cfg.rps() < 1.0 { 300 } else { 120 })
    }

    /// Fresh cache → served. Stale → served immediately to everyone except the single caller
    /// that wins the refresh. Empty → callers wait for the one in-flight load. The data lock is
    /// never held across a fetch.
    async fn cached_events(&self) -> Result<Arc<Vec<ParsedEvent>>> {
        let fresh = |c: &EventCache| {
            c.as_ref()
                .filter(|(at, _)| at.elapsed() < self.events_ttl())
                .map(|(_, ev)| ev.clone())
        };
        let cur = self.events.lock().unwrap().clone();
        if let Some(ev) = fresh(&cur) {
            return Ok(ev);
        }
        let _refresh = match (self.events_refresh.try_lock(), &cur) {
            (Ok(g), _) => g,
            (Err(_), Some((_, stale))) => return Ok(stale.clone()),
            (Err(_), None) => {
                let g = self.events_refresh.lock().await;
                if let Some((_, ev)) = self.events.lock().unwrap().clone() {
                    return Ok(ev); // the in-flight load finished
                }
                g
            }
        };
        if let Some(ev) = fresh(&self.events.lock().unwrap()) {
            return Ok(ev);
        }
        match self.fetch_events().await {
            Ok(all) => {
                self.data
                    .remember(all.iter().flat_map(|e| e.ids.iter().cloned()));
                let all = Arc::new(all);
                *self.events.lock().unwrap() = Some((Instant::now(), all.clone()));
                Ok(all)
            }
            Err(e) => match cur {
                Some((_, stale)) => {
                    tracing::warn!("jup-predict events refresh failed, serving stale: {e}");
                    Ok(stale)
                }
                None => Err(e),
            },
        }
    }

    async fn fetch_events(&self) -> Result<Vec<ParsedEvent>> {
        let mut all = vec![];
        for page in 0..EVENT_PAGES {
            let q = [
                ("provider", "polymarket".to_string()),
                ("includeMarkets", "true".into()),
                ("sortBy", "volume".into()),
                ("sortDirection", "desc".into()),
                ("start", (page * EVENT_PAGE).to_string()),
                ("end", ((page + 1) * EVENT_PAGE).to_string()),
            ];
            let v = match self.http.get(Prio::Events, "/events", &q).await {
                Ok(v) => v,
                // Serve a partial list rather than nothing once page 0 is in.
                Err(e) if page > 0 => {
                    tracing::warn!("jup-predict events page {page}: {e}");
                    break;
                }
                Err(e) => return Err(e),
            };
            all.extend(api::parse_events(&v));
            if v["pagination"]["hasNext"].as_bool() != Some(true) {
                break;
            }
        }
        Ok(all)
    }

    /// Fresh quote for one market (Polymarket CLOB midpoint).
    pub async fn ticker(&self, symbol: &str) -> Result<Ticker> {
        self.read_ticker(symbol).await
    }

    /// All positions of `owner`, with claimable / position pubkey details.
    /// Wallet (not venue) balances: (SOL, USDC). USDC sums every classic-Token USDC account.
    pub async fn wallet_balances(&self, owner: &Pubkey) -> Result<(f64, f64)> {
        let owner_s = owner.to_string();
        let (lamports, usdc) =
            tokio::try_join!(self.rpc.lamports(&owner_s), self.usdc_balance(owner))?;
        Ok((lamports as f64 / 1e9, usdc))
    }

    async fn usdc_balance(&self, owner: &Pubkey) -> Result<f64> {
        let accts = self
            .rpc
            .token_accounts(&owner.to_string(), tx::TOKEN_PROGRAM)
            .await?;
        Ok(accts
            .iter()
            .filter(|(_, t)| t.mint == USDC_MINT)
            .map(|(_, t)| t.amount as f64 / 1e6)
            .sum())
    }

    pub async fn positions(&self, owner: &Pubkey) -> Result<Vec<PredictPosition>> {
        self.positions_q(Prio::Account, &[("ownerPubkey", owner.to_string())])
            .await
    }

    async fn positions_q(
        &self,
        prio: Prio,
        filter: &[(&str, String)],
    ) -> Result<Vec<PredictPosition>> {
        let mut out = vec![];
        for page in 0..10 {
            let mut q = filter.to_vec();
            q.push(("start", (page * EVENT_PAGE).to_string()));
            q.push(("end", ((page + 1) * EVENT_PAGE).to_string()));
            let v = self.http.get(prio, "/positions", &q).await?;
            out.extend(api::parse_positions(&v));
            if v["pagination"]["hasNext"].as_bool() != Some(true) {
                break;
            }
        }
        Ok(out)
    }

    /// Orders whose account still exists (= pending; no cancel exists, keepers close them).
    pub async fn pending_orders(&self, owner: &Pubkey) -> Result<Vec<PendingOrder>> {
        let v = self
            .http
            .get(
                Prio::Account,
                "/orders",
                &[("ownerPubkey", owner.to_string())],
            )
            .await?;
        Ok(api::parse_orders(&v))
    }

    /// Claim a resolved winning position ($1/contract from the vault). `Ok(None)` when the API
    /// returns no tx ("no claim required" / already auto-claimed by the keeper).
    pub async fn claim(
        &self,
        position_pubkey: &str,
        signer: &dyn Signer,
    ) -> Result<Option<String>> {
        let guard = Guard {
            max_stable_out: 0,
            min_lamports: MIN_LAMPORTS_OTHER,
        };
        let r = self
            .submit(&Build::Claim(position_pubkey.into()), signer, guard, None)
            .await?;
        Ok(r.map(|(_, sig)| sig))
    }

    /// Validate + round the request into a `POST /orders` body and its guard limits.
    async fn plan_order(&self, req: &OrderRequest, owner: &Pubkey) -> Result<(Value, Guard)> {
        let is_yes = match req.outcome {
            Some(Side::Yes) => true,
            Some(Side::No) => false,
            _ => {
                return Err(rejected(
                    "outcome_required",
                    "prediction orders need outcome yes or no",
                ));
            }
        };
        if !matches!(req.kind, OrderKind::Market { .. }) {
            return Err(rejected(
                "market_only",
                "Jupiter Prediction supports market orders only",
            ));
        }
        let to_micro = |d: Decimal| (d * Decimal::from(1_000_000)).trunc().to_u64();
        match (req.side, &req.size) {
            (OrderSide::Buy, Size::Usd(usd)) => {
                // Round down: never deposit more than asked.
                let usd = usd.round_dp_with_strategy(6, ToZero);
                if usd < MIN_BUY_USD {
                    return Err(rejected("min_order", "Minimum order is $5"));
                }
                let amount =
                    to_micro(usd).ok_or_else(|| rejected("bad_size", "amount out of range"))?;
                let body = json!({"ownerPubkey": owner.to_string(), "marketId": req.symbol, "isYes": is_yes,
                    "isBuy": true, "depositAmount": amount.to_string(), "depositMint": USDC_MINT});
                Ok((
                    body,
                    Guard {
                        max_stable_out: amount,
                        min_lamports: MIN_LAMPORTS_BUY,
                    },
                ))
            }
            (OrderSide::Sell, Size::Base(shares)) => {
                // Fills floor to 0.01 contract; round down so we never sell more than asked.
                let shares = shares.round_dp_with_strategy(2, ToZero);
                let micro = to_micro(shares)
                    .filter(|m| *m > 0)
                    .ok_or_else(|| rejected("bad_size", "sell size rounds to 0 shares"))?;
                let filter = [
                    ("ownerPubkey", owner.to_string()),
                    ("marketId", req.symbol.clone()),
                    ("isYes", is_yes.to_string()),
                ];
                let pos = self
                    .positions_q(Prio::Trade, &filter)
                    .await?
                    .into_iter()
                    .find(|p| {
                        p.position.symbol == req.symbol && (p.position.side == Side::Yes) == is_yes
                    })
                    .ok_or_else(|| {
                        rejected("no_position", "no position to sell in this market/outcome")
                    })?;
                if micro > pos.contracts_micro {
                    return Err(rejected(
                        "exceeds_position",
                        format!("position holds {} shares", pos.position.size),
                    ));
                }
                let body = json!({"ownerPubkey": owner.to_string(), "positionPubkey": pos.pubkey, "isYes": is_yes,
                    "isBuy": false, "contractsMicro": micro.to_string()});
                Ok((
                    body,
                    Guard {
                        max_stable_out: 0,
                        min_lamports: MIN_LAMPORTS_OTHER,
                    },
                ))
            }
            _ => Err(rejected(
                "bad_size",
                "buys are sized in USD, sells in shares",
            )),
        }
    }

    /// Build → verify → simulate guard → sign user slot → (rebuild once if expired) → send.
    /// `Ok(None)` only when the build response carries no transaction.
    async fn submit(
        &self,
        build: &Build,
        signer: &dyn Signer,
        guard: Guard,
        client_id: Option<&str>,
    ) -> Result<Option<(Built, String)>> {
        let owner = signer.pubkey();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let v = match build {
                Build::Order(body) => self.http.post(Prio::Trade, "/orders", body).await?,
                Build::Claim(pk) => {
                    self.http
                        .post(
                            Prio::Trade,
                            &format!("/positions/{pk}/claim"),
                            &json!({"ownerPubkey": owner.to_string()}),
                        )
                        .await?
                }
            };
            if s(&v["transaction"]).is_none() && matches!(build, Build::Claim(_)) {
                tracing::info!("jup-predict claim: no tx returned: {}", v["message"]);
                return Ok(None);
            }
            let built = api::parse_built(&v)?;
            let mut tx = Tx::from_b64(&built.tx_b64)?;
            tx.verify(&owner, &tx::PREDICT_POLICY, &[])?;
            self.guard(&tx, &owner, &guard).await?;
            tx.sign_user(signer, SignPurpose::Trade).await?;
            // Touch ID may have taken longer than the co-signed blockhash lives.
            if self.rpc.block_height().await? + EXPIRY_MARGIN >= built.last_valid_block_height {
                if attempt == 1 {
                    tracing::warn!("jup-predict: blockhash expired before send, rebuilding once");
                    continue;
                }
                return Err(rejected(
                    "blockhash_expired",
                    "transaction expired before it could be sent; try again",
                ));
            }
            // Record THIS attempt's order + signature durably before anything leaves the machine.
            if let Some(cid) = client_id {
                let t = Track {
                    order_pubkey: built.order_pubkey.clone(),
                    signature: tx.signature_b58(),
                    last_valid_block_height: built.last_valid_block_height,
                    created_ms: now_ms(),
                };
                self.tracks.record(cid, t)?;
            }
            let sig = self.send(&tx, &built).await?;
            return Ok(Some((built, sig)));
        }
    }

    /// Pre-sign safety net (research checklist 5 + 7). Simulates the tx against EVERY token
    /// account the wallet holds (Token + Token-2022) and rejects unless, afterwards:
    /// - the wallet is still a plain System-owned account with no data (no Assign);
    /// - every token account is still owned by the user with the same delegate, no larger
    ///   delegated amount and the same close authority (no Approve / SetAuthority, even via CPI);
    /// - USDC+JupUSD fell by at most `max_stable_out`, every other mint did not fall at all;
    /// - at most `MAX_LAMPORTS_OUT` SOL left the wallet.
    async fn guard(&self, tx: &Tx, owner: &Pubkey, g: &Guard) -> Result<()> {
        let owner_s = owner.to_string();
        let lamports = self.rpc.lamports(&owner_s).await?;
        if lamports < g.min_lamports {
            return Err(rejected(
                "insufficient_sol",
                format!(
                    "need at least {} SOL for fees and rent",
                    g.min_lamports as f64 / 1e9
                ),
            ));
        }
        let mut addrs = vec![owner_s.clone()];
        let mut pre = vec![];
        for program in [tx::TOKEN_PROGRAM, tx::TOKEN_2022_PROGRAM] {
            for (a, st) in self.rpc.token_accounts(&owner_s, program).await? {
                addrs.push(a);
                pre.push(st);
            }
        }
        let post = self.rpc.simulate(&tx.to_b64(), &addrs).await?;
        check_post_state(&owner_s, lamports, &pre, &post, g.max_stable_out)
    }

    /// `/execute` when the build carries an execution context, else own RPC + confirm.
    async fn send(&self, tx: &Tx, built: &Built) -> Result<String> {
        let sig = tx.signature_b58();
        let Some(ctx) = &built.context else {
            return self.send_rpc(tx, built.last_valid_block_height).await;
        };
        let body = json!({"signedTransaction": tx.to_b64(), "context": ctx});
        match self
            .http
            .post_timeout(Prio::Trade, "/execute", &body, http::EXECUTE_TIMEOUT)
            .await
        {
            Ok(v) => match v["status"].as_str() {
                Some("Success") => Ok(s(&v["signature"]).unwrap_or(sig)),
                Some("Failed") => Err(rejected(
                    "execute_failed",
                    v["error"].as_str().unwrap_or("execution failed"),
                )),
                _ => Err(Error::Unknown(format!(
                    "execute: unexpected response {v}; tx {sig}"
                ))),
            },
            // Request refused before processing: safe to report as-is.
            Err(
                e @ (Error::Rejected { .. }
                | Error::GeoBlocked
                | Error::Auth(_)
                | Error::RateLimited { .. }),
            ) => Err(e),
            Err(e) => Err(Error::Unknown(format!("execute: {e}; tx {sig}"))),
        }
    }

    async fn send_rpc(&self, tx: &Tx, last_valid: u64) -> Result<String> {
        let (b64, sig) = (tx.to_b64(), tx.signature_b58());
        self.rpc
            .send(&b64)
            .await
            .map_err(|e| Error::Unknown(format!("send: {e}; tx {sig}")))?;
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            match self.rpc.signature_status(&sig).await {
                Ok(Some(Ok(()))) => return Ok(sig),
                Ok(Some(Err(e))) => return Err(rejected("tx_failed", e)),
                Ok(None) => {
                    if self.rpc.block_height().await.is_ok_and(|h| h > last_valid)
                        && matches!(self.rpc.signature_status(&sig).await, Ok(None))
                    {
                        return Err(rejected(
                            "blockhash_expired",
                            "transaction expired without landing",
                        ));
                    }
                    let _ = self.rpc.send(&b64).await; // rebroadcast (maxRetries 0)
                }
                Err(e) => tracing::warn!("jup-predict confirm {sig}: {e}"),
            }
        }
        Err(Error::Unknown(format!("not confirmed in time; tx {sig}")))
    }
}

#[async_trait]
impl Venue for JupPredict {
    fn id(&self) -> VenueId {
        VenueId::JupiterPredict
    }

    fn records_problem(&self) -> Option<String> {
        self.tracks.problem()
    }

    fn set_rpc(&self, url: &str) {
        self.rpc.set_url(url);
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(self
            .cached_events()
            .await?
            .iter()
            .flat_map(|e| e.markets.clone())
            .collect())
    }

    async fn tickers(&self) -> Result<Vec<Ticker>> {
        self.read_tickers().await
    }

    async fn events(&self) -> Result<Vec<PredictionEvent>> {
        Ok(self
            .cached_events()
            .await?
            .iter()
            .map(|e| e.event.clone())
            .collect())
    }

    async fn book(&self, symbol: &str) -> Result<Book> {
        self.read_book(symbol).await
    }

    /// Polymarket midpoint history bucketed to OHLC.
    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        self.read_candles(symbol, interval, from, to).await
    }

    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        let positions: Vec<_> = self
            .positions(owner)
            .await?
            .into_iter()
            .map(|p| p.position)
            .collect();
        let open_orders = self
            .pending_orders(owner)
            .await?
            .into_iter()
            .map(|o| OpenOrder {
                venue: VenueId::JupiterPredict,
                symbol: o.market_id,
                side: if o.is_buy {
                    OrderSide::Buy
                } else {
                    OrderSide::Sell
                },
                outcome: Some(o.side),
                price: None,
                size: o.contracts,
                status: OrderStatus::Pending,
                order_type: OpenOrderType::Market,
                trigger_price: None,
                reduce_only: false,
                terms: None,
                venue_order_id: o.order_pubkey,
                client_id: None,
                created_at: o.created_at.map(|s| s * 1000),
            })
            .collect();
        // Buys deposit USDC; RPC failure = unknown, not 0.
        let available_usd = match self.usdc_balance(owner).await {
            Ok(usd) => Some(usd),
            Err(e) => {
                tracing::warn!("jup-predict usdc balance: {e}");
                None
            }
        };
        Ok(VenueAccount {
            venue: VenueId::JupiterPredict,
            status: VenueStatus::Ok,
            equity_usd: positions.iter().map(|p| p.equity_usd).sum(),
            u_pnl: positions.iter().map(|p| p.u_pnl).sum(),
            positions,
            open_orders,
            collateral_usd: None,
            available_usd,
            margin_used_usd: None,
            balances: vec![],
            pools: vec![],
            twaps: vec![],
        })
    }

    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        run_split(self, subs, tx).await;
        Ok(())
    }

    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        self.tracks.claim(&req.client_id)?;
        let r = async {
            let (body, guard) = self.plan_order(req, &signer.pubkey()).await?;
            self.submit(&Build::Order(body), signer, guard, Some(&req.client_id))
                .await
        }
        .await;
        self.tracks.release(&req.client_id);
        let (built, sig) =
            r?.ok_or_else(|| Error::Decode("order build returned no transaction".into()))?;
        Ok(OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: built.order_pubkey,
            status: OrderStatus::Pending,
            filled_size: 0.0,
            avg_price: None,
            tx_signature: Some(sig),
            message: Some("order created; waiting for Jupiter keeper fill".into()),
        })
    }

    async fn cancel_order(
        &self,
        _symbol: &str,
        _venue_order_id: &str,
        _signer: &dyn Signer,
    ) -> Result<()> {
        Err(rejected(
            "no_cancel",
            "Jupiter has no cancel; pending orders are closed by its keeper",
        ))
    }

    async fn order_status(&self, _owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        // A record is written before every send, so no record = we can't prove anything
        // (another install, wiped data): never claim "absent", the caller must not re-place.
        let Some(t) = self.tracks.get(client_id) else {
            return Err(Error::Unknown(format!(
                "no local record of order {client_id}; check pending orders and history before retrying"
            )));
        };
        if let Some(op) = &t.order_pubkey {
            match self
                .http
                .get(Prio::Trade, &format!("/orders/status/{op}"), &[])
                .await
            {
                Ok(v) => return Ok(Some(api::parse_order_status(&v, client_id))),
                Err(Error::Rejected { .. }) => {} // no history yet: decide by the tx itself
                Err(e) => return Err(e),
            }
        }
        let result = |status, message: String| {
            Ok(Some(OrderResult {
                client_id: client_id.into(),
                venue_order_id: t.order_pubkey.clone(),
                status,
                filled_size: 0.0,
                avg_price: None,
                tx_signature: Some(t.signature.clone()),
                message: Some(message),
            }))
        };
        match self.rpc.signature_status(&t.signature).await? {
            Some(Ok(())) => result(OrderStatus::Pending, "landed; waiting for keeper".into()),
            Some(Err(e)) => result(OrderStatus::Rejected, format!("tx failed on-chain: {e}")),
            None if self.rpc.block_height().await? > t.last_valid_block_height => {
                // Expired: it can never land. Re-check once to close the race with a late land.
                match self.rpc.signature_status(&t.signature).await? {
                    None => Ok(None),
                    Some(_) => result(
                        OrderStatus::Pending,
                        "landed late; waiting for keeper".into(),
                    ),
                }
            }
            None => result(OrderStatus::Pending, "not landed yet".into()),
        }
    }
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
