//! Phoenix perps (Ellipsis Labs "Rise") venue for Desk.
//!
//! - Instructions come from the pinned `phoenix-rise` SDK (`ix` + `events`); prices/sizes are
//!   converted Decimal -> ticks/lots here, never through the SDK's f64 tickets.
//! - REST is rate-limited (~2 rps default) and only used for bootstrap/reconcile; live data is WS.
//! - Txs: v0, compute budget from simulation ×1.2, priority fee ([`Priority`]) from Helius
//!   `getPriorityFeeEstimate` (fallback `getRecentPrioritizationFees`), capped.
//! - `venue_order_id` = "{price_ticks}:{order_sequence_number}".
//! - Trader PDA index 0 only (the only activatable one while gated): subaccount 0 is cross margin,
//!   1 to 100 hold one isolated position each ([`isolated`]).

pub mod auth;
mod isolated;
pub mod journal;
pub mod rest;
pub mod tx;
pub mod units;
pub mod ws;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use desk_model::{
    Book, Candle, Decimal, Error, Event, Fill, FillHistory, FundingPayment, FundingRate,
    MarginMode, Market, OpenOrder, OrderKind, OrderRequest, OrderResult, OrderSide, Pubkey, Result,
    Side, SignPurpose, Signer, Subscription, Ticker, TpSl, Transfer, Venue, VenueAccount, VenueId,
};
use phoenix_rise::ix::prelude::Direction;
use serde_json::json;
pub use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey as SPubkey;
use tokio::sync::{Mutex, mpsc, watch};

use crate::rest::{ApiBook, ApiCandle, ApiMarket, ExchangeKeys, Http, TraderStateResponse};
use crate::tx::{Keys, Landed, Rpc, Trader};
use crate::units::{Units, reject};

#[derive(Debug, Clone)]
pub struct Config {
    pub api_url: String,
    pub ws_url: String,
    /// User-provided (e.g. Helius). Never hardcode a keyed URL.
    pub rpc_url: String,
    /// REST requests per second (anonymous budget is ~2–4 per IP).
    pub rest_rps: f64,
    /// After this, an unconfirmed order returns `Error::Unknown`.
    pub confirm_timeout: Duration,
    /// Market/IOC orders carry `last_valid_slot = current slot + this` (~60 s at 150).
    pub order_slot_window: u64,
    /// Where the client-id -> tx journal lives (app data dir). None = memory only.
    pub state_dir: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_url: "https://perp-api.phoenix.trade".into(),
            ws_url: "wss://perp-api.phoenix.trade/v1/ws".into(),
            rpc_url: "https://api.mainnet-beta.solana.com".into(),
            rest_rps: 2.0,
            confirm_timeout: Duration::from_secs(60),
            order_slot_window: 150,
            state_dir: None,
        }
    }
}

/// How much an order pays Solana to land sooner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    /// Helius' name for it, and the percentile of recent fees where Helius isn't there.
    pub(crate) fn level(self) -> (&'static str, usize) {
        match self {
            Self::Low => ("Medium", 50),
            Self::Normal => ("High", 75),
            Self::High => ("VeryHigh", 95),
        }
    }

    /// Most it pays, µlamports per CU.
    pub fn cap(self) -> u64 {
        match self {
            Self::Low => 50_000,
            Self::Normal => 200_000,
            Self::High => 1_000_000,
        }
    }
}

/// Older than this, a market order reads the book itself.
const TOP_FRESH: Duration = Duration::from_secs(2);

/// Best prices in ticks, as of `slot`.
#[derive(Clone, Copy)]
pub(crate) struct Top {
    pub bid: Option<u64>,
    pub ask: Option<u64>,
    pub slot: u64,
    pub at: std::time::Instant,
}

struct Meta {
    markets: HashMap<String, ApiMarket>,
    keys: Keys,
}

/// Most a deposit/withdraw may take in SOL beyond a SOL amount (fees + ATA rent).
const MAX_FUNDS_LAMPORTS: u64 = 10_000_000;

/// How many recent trader-PDA txs `order_status` scans for an id missing from the journal.
const RECONCILE_SCAN: usize = 50;

/// Most a first TP/SL may take in SOL beyond fees: conditional-orders account rent (~0.008).
const MAX_CONDITIONAL_ACCOUNT_LAMPORTS: u64 = 20_000_000;

/// ponytail: cancels per tx not measured against CU/account limits; 4 markets and 16 orders are
/// conservative.
const MAX_CANCEL_MARKETS_PER_TX: usize = 4;
const MAX_CANCELS_PER_TX: usize = 16;

const FILLS_PAGE: u32 = 100;
/// 20 000 fills.
const FILLS_MAX_PAGES: usize = 200;
/// Funding and collateral history: rows per page, pages per call.
const HISTORY_PAGE: u32 = 1_000;
const HISTORY_MAX_PAGES: usize = 50;

pub struct Phoenix {
    pub cfg: Config,
    http: Http,
    rpc: Rpc,
    pub auth: auth::Auth,
    meta: Mutex<Option<Arc<Meta>>>,
    journal: journal::Journal,
    isolated: isolated::Isolated,
    priority: std::sync::RwLock<Priority>,
    /// Best prices from the stream, so a market order needs no read before it is built.
    tops: std::sync::Mutex<HashMap<String, Top>>,
    /// Stats feed has no 24h high/low; filled from 1h candles.
    pub(crate) hilo: desk_model::HiLoCache,
}

/// By symbol, without the markets whose units can't be computed with.
fn usable(list: Vec<ApiMarket>) -> HashMap<String, ApiMarket> {
    let ok = |m: &ApiMarket| {
        let ok = m.units().is_usable();
        if !ok {
            tracing::warn!(symbol = %m.symbol, units = ?m.units(), "market left out: bad units");
        }
        ok
    };
    let list = list.into_iter().filter(ok);
    list.map(|m| (m.symbol.clone(), m)).collect()
}

/// Unsigned register tx: payer = authority, plus Phoenix's onboarder signature slot (left empty).
pub struct RegisterTx {
    pub message: solana_message::v0::Message,
    pub trader_pda: String,
    pub last_valid: u64,
}

fn has_exits(r: &OrderRequest) -> bool {
    r.take_profit.is_some() || r.stop_loss.is_some()
}

impl Phoenix {
    /// Rows of an account history (newest first) at or after `since`. `parse` gives each row's
    /// time and what to keep of it.
    async fn history<R: serde::de::DeserializeOwned, T>(
        &self,
        path: &str,
        since: i64,
        parse: impl Fn(&R) -> Result<(i64, Option<T>)>,
    ) -> Result<Vec<T>> {
        let first = format!("{path}?limit={HISTORY_PAGE}");
        match self.pages(&first, HISTORY_MAX_PAGES, since, parse).await? {
            (rows, None) => Ok(rows),
            // half a history would be a wrong total
            _ => Err(Error::too_long(path)),
        }
    }

    /// Second: the oldest row read, when there was more than `max_pages`.
    async fn pages<R: serde::de::DeserializeOwned, T>(
        &self,
        first: &str,
        max_pages: usize,
        since: i64,
        parse: impl Fn(&R) -> Result<(i64, Option<T>)>,
    ) -> Result<(Vec<T>, Option<i64>)> {
        let mut out = vec![];
        let mut reached = None;
        let mut cursor = String::new();
        for _ in 0..max_pages {
            let url = format!("{first}{cursor}");
            let page: rest::HistoryPage<R> = match self.http.get(&url).await {
                Err(Error::Http { status: 404, .. }) => return Err(Error::NotOnboarded),
                r => r?,
            };
            for row in &page.data {
                let (at, keep) = parse(row)?;
                if at < since {
                    return Ok((out, None));
                }
                // rows that aren't kept have no time
                reached = (at != i64::MAX).then_some(at).or(reached);
                out.extend(keep);
            }
            match page.next_cursor {
                Some(next) if page.has_more => {
                    // base64: `=`, `+` and `/` mean something else in a query
                    let next = next.replace('+', "%2B").replace('/', "%2F");
                    // not `nextCursor`: funding-history ignores that and answers page 1 again
                    cursor = format!("&cursor={}", next.replace('=', "%3D"));
                }
                _ => return Ok((out, None)),
            }
        }
        Ok((out, reached.or(Some(i64::MAX - 1))))
    }

    pub fn new(cfg: Config) -> Self {
        Self {
            http: Http::new(&cfg.api_url, cfg.rest_rps),
            rpc: Rpc::new(&cfg.rpc_url),
            auth: auth::Auth::default(),
            meta: Mutex::new(None),
            hilo: Default::default(),
            priority: Default::default(),
            tops: Default::default(),
            journal: journal::Journal::open(cfg.state_dir.as_deref()),
            isolated: isolated::Isolated::open(cfg.state_dir.as_deref()),
            cfg,
        }
    }

    pub fn set_priority(&self, p: Priority) {
        *self.priority.write().unwrap_or_else(|e| e.into_inner()) = p;
    }

    fn priority(&self) -> Priority {
        *self.priority.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn tops(&self) -> std::sync::MutexGuard<'_, HashMap<String, Top>> {
        self.tops.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Best price against `side`, and the slot it was seen at.
    async fn best_against(
        &self,
        symbol: &str,
        side: OrderSide,
        u: &Units,
    ) -> Result<(Option<u64>, u64)> {
        let top = self.tops().get(symbol).copied();
        if let Some(t) = top.filter(|t| t.at.elapsed() < TOP_FRESH) {
            let best = if side == OrderSide::Buy { t.ask } else { t.bid };
            return Ok((best, t.slot));
        }
        let (b, slot) = tokio::try_join!(self.book(symbol), self.rpc.slot())?;
        let levels = if side == OrderSide::Buy {
            &b.asks
        } else {
            &b.bids
        };
        let best = levels.first().and_then(|l| u.f64_to_ticks(l.price));
        Ok((best, slot))
    }

    async fn load_meta(&self) -> Result<Arc<Meta>> {
        let list: Vec<ApiMarket> = self.http.get("/v1/view/exchange/markets").await?;
        let keys: ExchangeKeys = self.http.get("/v1/view/exchange/keys").await?;
        let m = Arc::new(Meta {
            markets: usable(list),
            keys: Keys::parse(&keys)?,
        });
        *self.meta.lock().await = Some(m.clone());
        Ok(m)
    }

    async fn meta(&self) -> Result<Arc<Meta>> {
        if let Some(m) = self.meta.lock().await.clone() {
            return Ok(m);
        }
        self.load_meta().await
    }

    /// Market config; reloads once if the symbol is new.
    async fn market(&self, symbol: &str) -> Result<(ApiMarket, Keys)> {
        let mut meta = self.meta().await?;
        if !meta.markets.contains_key(symbol) {
            meta = self.load_meta().await?;
        }
        let m = meta
            .markets
            .get(symbol)
            .cloned()
            .ok_or_else(|| reject("unknown_symbol", symbol))?;
        Ok((m, meta.keys.clone()))
    }

    pub(crate) async fn units(&self, symbol: &str) -> Option<Units> {
        self.meta()
            .await
            .ok()?
            .markets
            .get(symbol)
            .map(ApiMarket::units)
    }

    /// Cached units only; never hits REST (WS hot path).
    pub(crate) fn cached_units(&self, symbol: &str) -> Option<Units> {
        self.meta
            .try_lock()
            .ok()?
            .as_ref()?
            .markets
            .get(symbol)
            .map(ApiMarket::units)
    }

    /// Fills `next_funding_at` from the cached market schedule (`statsSnapshot`).
    pub(crate) fn fill_next_funding(&self, symbol: &str, t: &mut Ticker) {
        t.next_funding_at = self.meta.try_lock().ok().and_then(|m| {
            m.as_ref()?
                .markets
                .get(symbol)?
                .next_funding_at(ws::now_ms())
        });
    }

    /// 24h high/low from 1h candles into `hilo`.
    pub(crate) async fn refresh_hilo(&self, symbol: String) -> Result<()> {
        let now = ws::now_ms() / 1000;
        let r = self.candles(&symbol, "1h", now - 86_400, now).await;
        self.hilo.put(symbol, r.as_deref().ok());
        r.map(drop)
    }

    /// Loads market metadata into the cache.
    pub(crate) async fn refresh_meta(&self) -> Result<()> {
        self.load_meta().await.map(drop)
    }

    /// Exchange account keys, for the collateral builders in [`tx`].
    pub async fn keys(&self) -> Result<Keys> {
        Ok(self.meta().await?.keys.clone())
    }

    async fn trader_state(&self, owner: &Pubkey) -> Result<TraderStateResponse> {
        let st = match self
            .http
            .get(&format!("/v1/trader/state/{owner}?traderPdaIndex=0"))
            .await
        {
            Err(Error::Http { status: 404, .. }) => Err(Error::NotOnboarded),
            r => r,
        }?;
        self.isolated.note(owner, &st);
        Ok(st)
    }

    pub(crate) async fn fetch_account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        let st = self.trader_state(owner).await?;
        let meta = self.meta().await?;
        let units = meta
            .markets
            .iter()
            .map(|(k, m)| (k.clone(), m.units()))
            .collect();
        rest::account_to_model(&st, &units)
    }

    /// Simulate (CU + early program-error check, before any Touch ID), sign, send, confirm.
    /// `on_signed(sig, last_valid_block_height)` runs before the first send; an error from it
    /// aborts without sending.
    pub async fn submit(
        &self,
        ixs: &[Instruction],
        signer: &dyn Signer,
        purpose: SignPurpose,
        on_signed: impl AsyncFnOnce(&str, u64) -> Result<()>,
    ) -> Result<(String, Landed)> {
        let pk = signer.pubkey();
        let payer = tx::spk(&pk);
        // Side by side: the blockhash is only the simulation's time old when it is signed.
        let (simulated, blockhash) =
            tokio::join!(self.simulate(ixs, &pk), self.rpc.latest_blockhash());
        let ((units, fee), (bh, last_valid)) = (simulated?, blockhash?);
        let full = tx::with_budget(tx::cu_limit(units), fee, ixs);
        let m = tx::compile(&payer, &full, bh)?;
        let (wire, sig) = tx::sign_message(&m, signer, purpose).await?;
        on_signed(&sig, last_valid).await?;
        match tx::send_and_confirm(&self.rpc, &wire, &sig, last_valid, self.cfg.confirm_timeout)
            .await?
        {
            Landed::Failed(e) => Err(tx::map_tx_error(&e, &full)),
            Landed::Expired => Err(reject(
                "expired",
                format!("{sig} never landed (blockhash expired)"),
            )),
            Landed::Ok => Ok((sig, Landed::Ok)),
        }
    }

    /// Read-only pre-trade check: build the order for `authority` and simulate it unsigned.
    /// Returns compute units, or the mapped program error. Never signs or sends.
    pub async fn simulate_order(&self, req: &OrderRequest, authority: &Pubkey) -> Result<u64> {
        self.simulate_orders(std::slice::from_ref(req), authority)
            .await
    }

    /// `simulate_order` for orders packed into one tx, as `place_orders` sends them.
    pub async fn simulate_orders(&self, reqs: &[OrderRequest], authority: &Pubkey) -> Result<u64> {
        let mut ixs = Vec::new();
        for req in reqs {
            ixs.extend(self.build_order(req, authority).await?.ixs());
        }
        self.simulate(&ixs, authority).await.map(|(cu, _)| cu)
    }

    async fn conditional_orders(&self, trader: Trader) -> Result<Option<Vec<u8>>> {
        self.rpc
            .account_data(&tx::conditional_orders_address(trader)?)
            .await
    }

    /// Bounds what a transaction that opens accounts may take from the wallet, before any
    /// Touch ID.
    async fn check_rent(
        &self,
        ixs: &[Instruction],
        authority: SPubkey,
        max_lamports: u64,
    ) -> Result<()> {
        let probe = tx::with_budget(tx::MAX_CU, 0, ixs);
        let m = tx::compile(&authority, &probe, solana_hash::Hash::default())?;
        self.check_cost(&m, &authority, max_lamports, "rent_unsafe")
            .await
    }

    async fn submit_trade(&self, ixs: &[Instruction], signer: &dyn Signer) -> Result<()> {
        self.submit(ixs, signer, SignPurpose::Trade, async |_: &str, _: u64| {
            Ok(())
        })
        .await
        .map(drop)
    }

    /// Cancel instructions for one TP/SL leg ("cond:gt" / "cond:lt") on `symbol`.
    async fn tpsl_cancel_ixs(
        &self,
        m: &ApiMarket,
        trader: Trader,
        direction: Direction,
    ) -> Result<Vec<Instruction>> {
        let none = || reject("not_found", format!("no TP/SL on {}", m.symbol));
        let data = self.conditional_orders(trader).await?.ok_or_else(none)?;
        let legs = tx::active_legs(&data, tx::asset_id(m)?, &[direction])?;
        let ixs = self.leg_cancel_ixs(m, trader, &legs).await?;
        if ixs.is_empty() {
            return Err(none());
        }
        Ok(ixs)
    }

    /// The exits that came with an order hang on it. The SDK shows the venue re-checks them once
    /// the order is gone, not that they outlive it, so what guards its filled part moves to the
    /// position in the same tx as the cancel. Empty when there is nothing to keep.
    async fn kept_exit_ixs(
        &self,
        m: &ApiMarket,
        keys: &Keys,
        owner: &Pubkey,
        trader: Trader,
        venue_order_id: &str,
    ) -> Result<Vec<Instruction>> {
        let Some(data) = self.conditional_orders(trader).await? else {
            return Ok(vec![]);
        };
        // no asset id: Desk refused TP/SL on it, so there are none
        let Ok(asset) = tx::asset_id(m) else {
            return Ok(vec![]);
        };
        let Some(own) = tx::attached_legs(&data, asset, venue_order_id)? else {
            return Ok(vec![]);
        };
        let state = self.trader_state(owner).await?;
        let known = rest::fill_of(&state, trader.index, &m.symbol, venue_order_id);
        // closed since
        let guards_short = own.legs.iter().any(|l| l.buys);
        if known
            .is_some_and(|(filled, held)| filled > 0 && (held == 0 || (held < 0) != guards_short))
        {
            return Ok(vec![]);
        }
        let (filled, held) = known.unwrap_or((own.fillable, i64::MAX));
        let filled = filled.max(own.fillable);
        if filled == 0 {
            return Ok(vec![]);
        }
        // all of the position covers fills that land before the cancel, too
        // shortcut: next to an older position such a late fill stays open; the size is the read one
        let lots = (held.unsigned_abs() > filled).then_some(filled);
        let mut ixs = vec![tx::position_tpsl_ix(m, keys, trader, own.pair, lots)?];
        ixs.extend(self.leg_cancel_ixs(m, trader, &own.legs).await?);
        Ok(ixs)
    }

    /// Cancel ixs for `legs` on `m`. Phoenix builds them from the
    /// direction (as its SDK examples do), so we never encode the on-chain leg flags ourselves.
    async fn leg_cancel_ixs(
        &self,
        m: &ApiMarket,
        trader: Trader,
        legs: &[tx::ActiveLeg],
    ) -> Result<Vec<Instruction>> {
        let mut ixs = Vec::new();
        for leg in legs {
            let built: Vec<tx::ApiIx> = self
                .http
                .post(
                    "/v1/ix/cancel-conditional-order",
                    &json!({
                        "authority": trader.authority.to_string(),
                        "traderPdaIndex": 0,
                        "traderSubaccountIndex": trader.index,
                        "isIsolated": trader.index > 0,
                        "symbol": m.symbol,
                        "conditionalOrderIndex": leg.index,
                        "executionDirection": tx::execution_direction(leg.direction),
                    }),
                    None,
                )
                .await?;
            for ix in &built {
                ixs.push(tx::api_ix(ix)?);
            }
        }
        Ok(ixs)
    }

    /// Market orders need a reference price (best opposite level); taking orders get a
    /// `last_valid_slot` so a late-landing tx can't fill at a stale price.
    async fn build_order(&self, req: &OrderRequest, authority: &Pubkey) -> Result<tx::OrderPlan> {
        let (m, keys) = self.market(&req.symbol).await?;
        let window = self.cfg.order_slot_window;
        let price = async {
            Ok(match req.kind {
                OrderKind::Market { .. } => {
                    let (best, slot) = self.best_against(&req.symbol, req.side, &m.units()).await?;
                    (best, Some(slot + window))
                }
                OrderKind::Limit {
                    tif: desk_model::TimeInForce::Ioc,
                    ..
                } => (None, Some(self.rpc.slot().await? + window)),
                OrderKind::Limit { .. } | OrderKind::Stop { .. } => (None, None),
            })
        };
        let ((ref_ticks, last_valid_slot), seat) =
            tokio::try_join!(price, self.seat(&m, authority))?;
        let trader = Trader {
            authority: tx::spk(authority),
            index: seat.as_ref().map_or(0, |(s, _)| s.index),
        };
        let mut plan = tx::order_ix(req, &m, &keys, trader, ref_ticks, last_valid_slot)?;
        if let Some(seat) = seat {
            self.surround(req, &m, &keys, authority, seat, &mut plan)?;
        }
        Ok(plan)
    }

    /// Claims the id atomically (a concurrent duplicate is rejected before anything is built),
    /// then builds. A failed build frees the id for a retry.
    async fn claim_and_build(
        &self,
        req: &OrderRequest,
        authority: &Pubkey,
    ) -> Result<tx::OrderPlan> {
        self.journal.claim(&req.client_id, &req.symbol).await?;
        let plan = self.build_order(req, authority).await;
        if plan.is_err() {
            self.journal.release_unsigned(&req.client_id).await;
        }
        plan
    }

    /// Every built order in one tx, all from one account. `data`: its conditional orders account.
    /// The journal maps each client id to the tx before it's sent.
    /// `first` runs before them.
    async fn send_packed(
        &self,
        first: Vec<Instruction>,
        built: &[(&OrderRequest, &tx::OrderPlan)],
        data: Option<Vec<u8>>,
        signer: &dyn Signer,
    ) -> Result<String> {
        let mut ixs = first;
        let mut rent = 0;
        let mut replaced = BTreeSet::new();
        for (_, p) in built {
            ixs.extend(p.before.clone());
            if p.opens_child {
                rent += isolated::MAX_CHILD_LAMPORTS;
            }
        }
        if data.is_none()
            && let Some((_, p)) = built.iter().find(|(r, _)| has_exits(r))
        {
            ixs.push(tx::create_conditional_orders_ix(p.trader)?);
            rent += MAX_CONDITIONAL_ACCOUNT_LAMPORTS;
        }
        for (r, p) in built {
            ixs.push(p.ix.clone());
            // after the fill, so a failed order leaves the old exits in place
            if p.then.is_some()
                && let Some(data) = &data
                && replaced.insert(&r.symbol)
            {
                let (m, _) = self.market(&r.symbol).await?;
                let legs = tx::replaced_legs(r, &m, data)?;
                ixs.extend(self.leg_cancel_ixs(&m, p.trader, &legs).await?);
            }
            ixs.extend(p.then.clone());
            ixs.extend(p.after.clone());
        }
        if rent > 0 {
            self.check_rent(&ixs, tx::spk(&signer.pubkey()), rent)
                .await?;
        }
        let (sig, _) = self
            .submit(
                &ixs,
                signer,
                SignPurpose::Trade,
                async |sig: &str, last_valid: u64| {
                    for (r, p) in built {
                        self.journal
                            .record(&r.client_id, sig, last_valid, p.lots)
                            .await?;
                    }
                    Ok(())
                },
            )
            .await?;
        for (r, p) in built.iter().filter(|(_, p)| p.trader.index > 0) {
            (self.isolated).opened(&signer.pubkey(), &r.symbol, p.trader.index);
        }
        Ok(sig)
    }

    /// One result per request, in order. A build failure is that order's alone; a tx failure
    /// (they land or fail together) is every built order's.
    async fn place_packed(
        &self,
        first: Vec<Instruction>,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let authority = signer.pubkey();
        let building = async {
            let mut plans = Vec::with_capacity(reqs.len());
            for req in reqs {
                plans.push(self.claim_and_build(req, &authority).await);
            }
            plans
        };
        let exits = async {
            match reqs.iter().any(has_exits) {
                true => self.conditional_orders(tx::spk(&authority).into()).await,
                false => Ok(None),
            }
        };
        let (plans, mut exits) = tokio::join!(building, exits);
        // `place_orders` sends isolated orders one by one
        if let [Ok(p)] = &plans[..]
            && p.trader.index > 0
            && has_exits(&reqs[0])
        {
            exits = match p.opens_child {
                true => Ok(None),
                false => self.conditional_orders(p.trader).await,
            };
        }
        let built: Vec<(&OrderRequest, &tx::OrderPlan)> = reqs
            .iter()
            .zip(&plans)
            .filter_map(|(r, p)| Some((r, p.as_ref().ok()?)))
            .collect();
        let sent = match built.is_empty() {
            true => Err(Error::Other("no order could be built".into())),
            false => match exits {
                Ok(data) => self.send_packed(first, &built, data, signer).await,
                Err(e) => Err(e),
            },
        };
        let mut out = Vec::with_capacity(reqs.len());
        for (req, plan) in reqs.iter().zip(&plans) {
            out.push(match (plan, &sent) {
                (Err(e), _) => Err(e.clone()),
                (Ok(_), Err(e)) => {
                    self.journal.release_unsigned(&req.client_id).await;
                    Err(e.clone())
                }
                (Ok(p), Ok(sig)) => {
                    self.result_from_chain(sig, &req.symbol, Some(p.lots), &req.client_id)
                        .await
                }
            });
        }
        out
    }

    /// (units consumed, priority fee) for `ixs` paid by `payer`, unsigned. Read-only.
    pub async fn simulate(&self, ixs: &[Instruction], payer: &Pubkey) -> Result<(u64, u64)> {
        let level = self.priority();
        let writable = tx::writable_accounts(ixs);
        // The fee changes nothing but what the wallet must hold: try with the most it can be
        // while the real one is read, and again with the real one if that was too much.
        let (fee, probed) = tokio::join!(
            self.rpc.priority_fee(&writable, level),
            self.probe(ixs, payer, level.cap()),
        );
        match probed {
            Err(Error::Rejected { code, .. })
                if fee < level.cap()
                    && (code.starts_with("InsufficientFundsFor")
                        || code == tx::INSUFFICIENT_SOL) =>
            {
                Ok((self.probe(ixs, payer, fee).await?, fee))
            }
            r => Ok((r?, fee)),
        }
    }

    async fn probe(&self, ixs: &[Instruction], payer: &Pubkey, fee: u64) -> Result<u64> {
        let probe = tx::with_budget(tx::MAX_CU, fee, ixs);
        // Blockhash is replaced by the RPC (replaceRecentBlockhash).
        let m = tx::compile(&tx::spk(payer), &probe, solana_hash::Hash::default())?;
        let unsigned = tx::wire(
            &vec![[0u8; 64]; m.header.num_required_signatures as usize],
            &tx::message_bytes(&m),
        );
        let (err, units, logs) = self.rpc.simulate(&unsigned).await?;
        if let Some(err) = err {
            return Err(tx::map_sim_error(&err, &logs, &probe));
        }
        Ok(units.unwrap_or(tx::MAX_CU as u64))
    }

    /// Fill/rest outcome from the confirmed tx's Phoenix events. getTransaction can lag
    /// confirmation briefly, so retry a few times before giving up.
    /// `lots` = requested size if known (None when reconciled from history: then whatever
    /// filled without resting counts as filled).
    async fn result_from_chain(
        &self,
        sig: &str,
        symbol: &str,
        lots: Option<u64>,
        client_id: &str,
    ) -> Result<OrderResult> {
        for wait in [200, 200, 400, 800, 1000, 1000, 1400] {
            match self.rpc.transaction(sig).await {
                Ok(v) if !v.is_null() => {
                    return self.result_from_tx(&v, sig, symbol, lots, client_id).await;
                }
                _ => tokio::time::sleep(Duration::from_millis(wait)).await,
            }
        }
        Err(Error::Unknown(format!(
            "{sig}: landed but tx not readable yet"
        )))
    }

    async fn result_from_tx(
        &self,
        v: &serde_json::Value,
        sig: &str,
        symbol: &str,
        lots: Option<u64>,
        client_id: &str,
    ) -> Result<OrderResult> {
        let u = self
            .units(symbol)
            .await
            .ok_or_else(|| reject("unknown_symbol", symbol))?;
        if !v["meta"]["err"].is_null() {
            return Ok(rejected(client_id, sig, &v["meta"]["err"].to_string()));
        }
        let f = tx::parse_fills(v, tx::client_order_id(client_id))
            .map_err(|e| Error::Unknown(format!("{sig} landed, events unreadable: {e}")))?;
        Ok(tx::fills_to_result(
            &f,
            &u,
            lots.unwrap_or(f.base_lots),
            client_id,
            sig,
        ))
    }

    /// Id not in the journal (restart without state_dir, other process): scan recent trader-PDA
    /// txs for the client order id. Not found proves nothing -> Unknown.
    async fn reconcile_from_history(
        &self,
        owner: &Pubkey,
        client_id: &str,
    ) -> Result<Option<OrderResult>> {
        let coid = tx::client_order_id(client_id);
        let meta = self.meta().await?;
        let sigs = self
            .rpc
            .signatures_for(&tx::trader_pda(&tx::spk(owner)), RECONCILE_SCAN)
            .await?;
        for sig in sigs {
            let v = self.rpc.transaction(&sig).await?;
            if v.is_null() || !tx::tx_has_client_order_id(&v, coid) {
                continue;
            }
            let keys = tx::tx_account_keys(&v);
            let symbol = meta
                .markets
                .values()
                .find(|m| keys.contains(&m.market_pubkey))
                .map(|m| m.symbol.clone())
                .ok_or_else(|| Error::Unknown(format!("{sig}: market not recognised")))?;
            return self
                .result_from_tx(&v, &sig, &symbol, None, client_id)
                .await
                .map(Some);
        }
        Err(Error::Unknown(format!(
            "{client_id}: not in journal or last {RECONCILE_SCAN} trader txs"
        )))
    }

    async fn order_status_inner(
        &self,
        owner: &Pubkey,
        client_id: &str,
    ) -> Result<Option<OrderResult>> {
        let Some(s) = self.journal.get(client_id).await else {
            return self.reconcile_from_history(owner, client_id).await;
        };
        let Some(sig) = s.sig else {
            return Err(Error::Unknown(format!("{client_id}: being signed")));
        };
        let landed = match self.rpc.status(&sig).await? {
            Some(_) => Landed::Ok,
            None if self.rpc.block_height().await? > s.last_valid => {
                tx::after_expiry(&self.rpc, &sig).await?
            }
            None => return Err(Error::Unknown(format!("{sig} still pending"))),
        };
        match landed {
            Landed::Expired => Ok(None),
            _ => self
                .result_from_chain(&sig, &s.symbol, Some(s.lots), client_id)
                .await
                .map(Some),
        }
    }

    // ---------- onboarding (no-referral path) ----------

    /// Read-only: asks Phoenix for the register instructions and compiles them with a fresh
    /// blockhash. Safe to call for any pubkey.
    pub async fn build_register_tx(&self, authority: &Pubkey) -> Result<RegisterTx> {
        let pk = authority.to_string();
        let resp: tx::BuildRegisterResp = self
            .http
            .post(
                "/v1/exchange/build-register-ixs",
                &json!({"traderAuthority": pk, "txFeePayer": pk}),
                None,
            )
            .await?;
        let ixs = resp
            .instructions
            .iter()
            .map(tx::api_ix)
            .collect::<Result<Vec<_>>>()?;
        let (bh, last_valid) = self.rpc.latest_blockhash().await?;
        let message = tx::compile(&tx::spk(authority), &ixs, bh)?;
        tx::verify_register(
            &message,
            &tx::spk(authority),
            &tx::parse_pk(&resp.trader_onboarder)?,
        )?;
        Ok(RegisterTx {
            message,
            trader_pda: resp.trader_pda,
            last_valid,
        })
    }

    /// Simulate `m` unsigned and bound the lamports it takes from `authority`.
    async fn check_cost(
        &self,
        m: &solana_message::v0::Message,
        authority: &solana_pubkey::Pubkey,
        max_lamports: u64,
        code: &str,
    ) -> Result<()> {
        let before = self.rpc.balance(authority).await?;
        let unsigned = tx::wire(
            &vec![[0u8; 64]; m.header.num_required_signatures as usize],
            &tx::message_bytes(m),
        );
        let (err, after, logs) = self
            .rpc
            .simulate_lamports_after(&unsigned, authority)
            .await?;
        if let Some(e) = err {
            return Err(tx::map_sim_error(&e, &logs, &[]));
        }
        let spent = before.saturating_sub(after.unwrap_or(0));
        if spent > max_lamports {
            return Err(reject(code, format!("tx would cost {spent} lamports")));
        }
        Ok(())
    }

    /// STATE-CHANGING: move USDC/SOL collateral in (`deposit`) or out. Simulated with a SOL
    /// cost bound before Touch ID; sent once, an unconfirmed tx is `Unknown`, never retried.
    pub async fn move_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: desk_model::Decimal,
        signer: &dyn Signer,
    ) -> Result<String> {
        let auth = tx::spk(&signer.pubkey());
        let (ixs, sol_out) = tx::funds_ixs(&self.keys().await?, auth, deposit, asset, amount)?;
        let probe = tx::with_budget(tx::MAX_CU, 0, &ixs);
        let m = tx::compile(&auth, &probe, solana_hash::Hash::default())?;
        self.check_cost(&m, &auth, sol_out + MAX_FUNDS_LAMPORTS, "funds_unsafe")
            .await?;
        let purpose = match deposit {
            true => SignPurpose::Deposit,
            false => SignPurpose::Withdraw,
        };
        self.submit(&ixs, signer, purpose, async |_: &str, _: u64| Ok(()))
            .await
            .map(|(sig, _)| sig)
    }

    /// Read-only: the `move_funds` tx for `authority`, simulated unsigned. Returns CU used.
    pub async fn simulate_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: desk_model::Decimal,
        authority: &Pubkey,
    ) -> Result<u64> {
        let (ixs, _) = tx::funds_ixs(
            &self.keys().await?,
            tx::spk(authority),
            deposit,
            asset,
            amount,
        )?;
        self.simulate(&ixs, authority).await.map(|(cu, _)| cu)
    }

    /// STATE-CHANGING (user pays ~0.028 SOL rent + fees, measured 2026-12-08): sign (Approve), hand to Phoenix which adds the
    /// onboarder signature and submits, then confirm. Returns the tx signature.
    pub async fn register(&self, signer: &dyn Signer) -> Result<String> {
        let pk = signer.pubkey();
        let r = self.build_register_tx(&pk).await?;
        self.check_cost(
            &r.message,
            &tx::spk(&pk),
            tx::MAX_REGISTER_LAMPORTS,
            "register_unsafe",
        )
        .await?;
        let (wire, _) = tx::sign_message(&r.message, signer, SignPurpose::Approve).await?;
        #[derive(serde::Deserialize)]
        struct Resp {
            signature: String,
        }
        let body = json!({
            "transaction": base64::engine::general_purpose::STANDARD.encode(&wire),
            "traderAuthority": pk.to_string(),
            "txFeePayer": pk.to_string(),
            "traderPdaIndex": 0,
            "traderSubaccountIndex": 0,
        });
        let resp: Resp = self
            .http
            .post("/v1/exchange/send-register-ixs", &body, None)
            .await?;
        // Phoenix submitted it; we only poll (rebroadcasting our partial tx would be invalid).
        match tx::confirm_only(
            &self.rpc,
            &resp.signature,
            r.last_valid,
            self.cfg.confirm_timeout,
        )
        .await?
        {
            Landed::Ok => Ok(resp.signature),
            Landed::Failed(e) => Err(tx::map_tx_error(&e, &[])),
            Landed::Expired => Err(reject("expired", "register tx never landed")),
        }
    }
}

/// Order ids by market, split into txs.
fn cancel_packs(orders: &[OpenOrder]) -> Vec<BTreeMap<&str, Vec<String>>> {
    let mut sorted: Vec<_> = orders.iter().collect();
    sorted.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    let mut packs: Vec<BTreeMap<&str, Vec<String>>> = vec![];
    for o in sorted {
        let has_room = packs.last().is_some_and(|p| {
            p.values().map(Vec::len).sum::<usize>() < MAX_CANCELS_PER_TX
                && (p.contains_key(o.symbol.as_str()) || p.len() < MAX_CANCEL_MARKETS_PER_TX)
        });
        if !has_room {
            packs.push(BTreeMap::new());
        }
        let pack = packs.last_mut().expect("just added");
        let ids = pack.entry(o.symbol.as_str()).or_default();
        ids.push(o.venue_order_id.clone());
    }
    packs
}

fn rejected(client_id: &str, sig: &str, msg: &str) -> OrderResult {
    OrderResult {
        client_id: client_id.into(),
        venue_order_id: None,
        status: desk_model::OrderStatus::Rejected,
        filled_size: 0.0,
        avg_price: None,
        tx_signature: Some(sig.into()),
        message: Some(msg.into()),
    }
}

/// Places `reqs` in packs of `size`. Once the user declines Touch ID no later pack
/// is offered: they all fail with that error, so approving a later prompt can't leave a partial
/// batch.
async fn in_packs<'a, F, Fut>(
    reqs: &'a [OrderRequest],
    size: usize,
    mut place: F,
) -> Vec<Result<OrderResult>>
where
    F: FnMut(&'a [OrderRequest]) -> Fut,
    Fut: std::future::Future<Output = Vec<Result<OrderResult>>>,
{
    let mut out = Vec::with_capacity(reqs.len());
    for chunk in reqs.chunks(size) {
        let results = place(chunk).await;
        let declined = results.iter().find_map(|r| match r {
            Err(e @ Error::Signer(_)) => Some(e.clone()),
            _ => None,
        });
        out.extend(results);
        if let Some(e) = declined {
            out.extend((out.len()..reqs.len()).map(|_| Err(e.clone())));
            break;
        }
    }
    out
}

#[async_trait]
impl Venue for Phoenix {
    fn id(&self) -> VenueId {
        VenueId::Phoenix
    }

    fn records_problem(&self) -> Option<String> {
        let found = [self.journal.problem(), self.isolated.problem()];
        let found: Vec<String> = found.into_iter().flatten().collect();
        (!found.is_empty()).then(|| found.join("\n"))
    }

    fn set_rpc(&self, url: &str) {
        self.rpc.set_url(url);
    }

    async fn markets(&self) -> Result<Vec<Market>> {
        let meta = self.load_meta().await?;
        let mut v: Vec<Market> = meta
            .markets
            .values()
            .filter(|m| m.market_status != "tombstoned")
            .map(ApiMarket::to_model)
            .collect();
        v.sort_by(|a, b| a.symbol.cmp(&b.symbol));
        Ok(v)
    }

    /// No bulk REST stats exist; one short-lived WS read of `marketStatsV2` covers all markets.
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        // Funding schedule comes from market meta; tickers without it just lack next_funding_at.
        let _ = self.meta().await;
        let mut v = ws::snapshot_tickers(&self.cfg.ws_url).await?;
        for t in &mut v {
            let symbol = t.market_id.trim_start_matches("phoenix:").to_owned();
            self.fill_next_funding(&symbol, t);
        }
        Ok(v)
    }

    async fn book(&self, symbol: &str) -> Result<Book> {
        let u = self.market(symbol).await?.0.units();
        let b: ApiBook = self
            .http
            .get(&format!("/v1/view/orderbook/{symbol}"))
            .await?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Ok(rest::book_to_model(&b.bids, &b.asks, &u, now))
    }

    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        rest::check_interval(interval)?;
        let step = desk_model::candles::interval_secs(interval).unwrap_or(60);
        let mut c: Vec<ApiCandle> = vec![];
        for (a, b) in desk_model::candles::windows(from, to, step, rest::CANDLES_MAX) {
            let page: Vec<ApiCandle> = self
                .http
                .get(&format!(
                    "/v1/candles/{symbol}?timeframe={interval}&startTime={}&endTime={}&limit={}",
                    a * 1000,
                    b * 1000,
                    rest::CANDLES_MAX
                ))
                .await?;
            c.extend(page);
        }
        let units = self.cached_units(symbol);
        let v: Vec<Candle> = c
            .iter()
            .map(|c| c.to_model(1000))
            .map(|c| match &units {
                Some(u) => rest::snap_candle(c, u),
                None => c,
            })
            .filter(|c| c.time >= from && c.time <= to)
            .collect();
        Ok(desk_model::candles::dedup(v))
    }

    /// Hourly settled rates from `/v1/funding/{sym}/rates` (percent per hour), back to listing.
    /// One request spans < 1 year and returns the newest `limit` points, so walk windows.
    async fn funding_history(&self, symbol: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        let mut out = vec![];
        let mut end = to.min(ws::now_ms());
        while end > from {
            let start = (end - rest::FUNDING_WINDOW_MS).max(from);
            let page: rest::FundingRates = self
                .http
                .get(&format!(
                    "/v1/funding/{symbol}/rates?startTime={start}&endTime={end}&limit={}",
                    rest::FUNDING_LIMIT
                ))
                .await?;
            let rows = page.to_model();
            let full = rows.len() >= rest::FUNDING_LIMIT;
            let oldest = rows.first().map(|r| r.time);
            out.extend(rows.into_iter().filter(|r| (from..=to).contains(&r.time)));
            end = match (full, oldest) {
                // capped: the newest `limit` came back; continue just before the oldest
                (true, Some(t)) => t - 1,
                (false, Some(_)) => start - 1,
                // an empty window = before listing
                (_, None) => break,
            };
        }
        out.sort_by_key(|r| r.time);
        out.dedup_by_key(|r| r.time);
        Ok(out)
    }

    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        self.fetch_account(owner).await
    }

    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        ws::run(self, subs, tx).await
    }

    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        self.place_packed(vec![], std::slice::from_ref(req), signer)
            .await
            .remove(0)
    }

    /// Up to `MAX_ORDERS_PER_TX` orders per tx: one Touch ID and one landing per chunk.
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let owner = signer.pubkey();
        let mut size = tx::MAX_ORDERS_PER_TX;
        for r in reqs {
            // each brings its own account and margin
            if self.may_be_isolated(&r.symbol, &owner).await {
                size = 1;
            }
        }
        in_packs(reqs, size, |chunk| self.place_packed(vec![], chunk, signer)).await
    }

    async fn cancel_order(
        &self,
        symbol: &str,
        venue_order_id: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let (m, keys) = self.market(symbol).await?;
        let owner = signer.pubkey();
        let leg = tx::parse_conditional_order_id(venue_order_id)?;
        let id = leg.is_none().then_some(venue_order_id);
        let trader = self.trader_of(&m, &owner, id).await?;
        let ixs = match leg {
            Some(direction) => self.tpsl_cancel_ixs(&m, trader, direction).await?,
            None => {
                let kept = self
                    .kept_exit_ixs(&m, &keys, &owner, trader, venue_order_id)
                    .await?;
                let keeps = !kept.is_empty();
                let mut ixs = kept;
                ixs.push(tx::cancel_ix(
                    &m,
                    &keys,
                    trader,
                    &[venue_order_id.to_owned()],
                )?);
                if trader.index > 0 {
                    ixs.push(isolated::sweep_ix(&keys, trader)?);
                }
                return (self.submit_trade(&ixs, signer).await).map_err(|e| match e {
                    Error::Rejected { code, message } if keeps => Error::Rejected {
                        code,
                        message: format!(
                            "not cancelled: the take-profit / stop-loss of its filled part couldn't be kept. Remove those first to cancel it anyway ({message})"
                        ),
                    },
                    e => e,
                });
            }
        };
        self.submit_trade(&ixs, signer).await
    }

    /// The cancel and the new order in one tx: both happen or neither does.
    async fn move_order(
        &self,
        venue_order_id: &str,
        req: &OrderRequest,
        signer: &dyn Signer,
    ) -> Result<Option<OrderResult>> {
        if !matches!(req.kind, OrderKind::Limit { .. }) {
            return Ok(None);
        }
        let (m, keys) = self.market(&req.symbol).await?;
        let owner = signer.pubkey();
        let trader = self.trader_of(&m, &owner, Some(venue_order_id)).await?;
        // the new one would need its margin on top of the old one's, which may not be there
        if trader.index > 0 || self.may_be_isolated(&req.symbol, &owner).await {
            return Err(reject(
                "isolated_move",
                "an order on isolated margin can't be moved on Phoenix. Cancel it and place a new one",
            ));
        }
        let mut first = self
            .kept_exit_ixs(&m, &keys, &owner, trader, venue_order_id)
            .await?;
        first.push(tx::cancel_ix(
            &m,
            &keys,
            trader,
            &[venue_order_id.to_owned()],
        )?);
        self.place_packed(first, std::slice::from_ref(req), signer)
            .await
            .remove(0)
            .map(Some)
    }

    /// Cancels the existing leg in each given direction, then places the new pair: one tx.
    async fn set_position_tpsl(
        &self,
        symbol: &str,
        position_side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
        signer: &dyn Signer,
    ) -> Result<()> {
        let long = match position_side {
            Side::Long => true,
            Side::Short => false,
            other => {
                return Err(reject(
                    "local_side",
                    format!("{other:?} is not a perp side"),
                ));
            }
        };
        let (m, keys) = self.market(symbol).await?;
        let trader = self.trader_of(&m, &signer.pubkey(), None).await?;
        let pair = tx::trigger_pair(take_profit, stop_loss, long, &m.units())?
            .ok_or_else(|| reject("local_tpsl", "no TP or SL given"))?;
        let place = tx::position_tpsl_ix(&m, &keys, trader, pair, None)?;
        let ixs = match self.conditional_orders(trader).await? {
            Some(data) => {
                let legs = tx::active_legs(&data, tx::asset_id(&m)?, &pair.directions())?;
                let mut ixs = self.leg_cancel_ixs(&m, trader, &legs).await?;
                ixs.push(place);
                ixs
            }
            None => {
                let ixs = vec![tx::create_conditional_orders_ix(trader)?, place];
                self.check_rent(&ixs, trader.authority, MAX_CONDITIONAL_ACCOUNT_LAMPORTS)
                    .await?;
                ixs
            }
        };
        self.submit_trade(&ixs, signer).await
    }

    /// Order by order: the venue's own cancel-all also drops the TP/SL that came with an order,
    /// even when it already guards a position.
    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        let acct = self.fetch_account(&signer.pubkey()).await?;
        let mut orders = acct.open_orders;
        orders.retain(|o| !o.is_protective() && symbol.is_none_or(|s| s == o.symbol));
        let authority = tx::spk(&signer.pubkey());
        let mut done = 0;
        let total = orders.len();
        let stopped = |done: usize, e: Error| match done {
            0 => e,
            n => Error::Other(format!("cancelled {n} of {total} orders: {e}")),
        };
        let owner = signer.pubkey();
        let mut cross = vec![];
        for o in orders {
            let (m, _) = self.market(&o.symbol).await?;
            let id = Some(o.venue_order_id.as_str());
            if self.trader_of(&m, &owner, id).await?.index == 0 {
                cross.push(o);
                continue;
            }
            (self
                .cancel_order(&o.symbol, &o.venue_order_id, signer)
                .await)
                .map_err(|e| stopped(done, e))?;
            done += 1;
        }
        orders = cross;
        // one by one where a part fill may need its exits kept
        if !orders.is_empty()
            && let Some(data) = self.conditional_orders(authority.into()).await?
        {
            let mut plain = vec![];
            for o in orders {
                let (m, _) = self.market(&o.symbol).await?;
                let own = match tx::asset_id(&m) {
                    Ok(asset) => tx::attached_legs(&data, asset, &o.venue_order_id)?,
                    Err(_) => None,
                };
                if own.is_none() {
                    plain.push(o);
                    continue;
                }
                (self
                    .cancel_order(&o.symbol, &o.venue_order_id, signer)
                    .await)
                    .map_err(|e| stopped(done, e))?;
                done += 1;
            }
            orders = plain;
        }
        for pack in cancel_packs(&orders) {
            let sending = async {
                let mut ixs = Vec::with_capacity(pack.len());
                for (sym, ids) in &pack {
                    let (m, keys) = self.market(sym).await?;
                    ixs.push(tx::cancel_ix(&m, &keys, authority, ids)?);
                }
                self.submit_trade(&ixs, signer).await
            };
            sending.await.map_err(|e| stopped(done, e))?;
            done += pack.values().map(Vec::len).sum::<usize>();
        }
        Ok(done as u32)
    }

    async fn margin_mode(&self, owner: &Pubkey, symbol: &str) -> Result<Option<MarginMode>> {
        self.mode_of(owner, symbol).await.map(Some)
    }

    async fn set_margin_mode(
        &self,
        symbol: &str,
        mode: MarginMode,
        signer: &dyn Signer,
    ) -> Result<()> {
        self.change_mode(symbol, mode, &signer.pubkey()).await
    }

    async fn move_margin(
        &self,
        symbol: &str,
        position_side: Side,
        usd: Decimal,
        signer: &dyn Signer,
    ) -> Result<()> {
        let ixs = self
            .margin_ixs(symbol, position_side, usd, &signer.pubkey())
            .await?;
        self.submit_trade(&ixs, signer).await
    }

    async fn fills(&self, owner: &Pubkey) -> Result<Vec<Fill>> {
        let page: rest::TradeHistoryPage = match self
            .http
            .get(&format!(
                "/v1/users/{owner}/trades_v2?traderPdaIndex=0&limit={FILLS_PAGE}"
            ))
            .await
        {
            Err(Error::Http { status: 404, .. }) => return Err(Error::NotOnboarded),
            r => r?,
        };
        Ok(rest::trades_to_fills(&page))
    }

    async fn fills_since(&self, owner: &Pubkey, since: i64) -> Result<FillHistory> {
        let first = format!("/v1/users/{owner}/trades_v2?traderPdaIndex=0&limit={FILLS_PAGE}");
        let (fills, cut) = self
            .pages(&first, FILLS_MAX_PAGES, since, |t| {
                let fill = rest::trade_to_fill(t).ok_or_else(|| {
                    Error::Decode(format!("trade history row at {}", t.timestamp))
                })?;
                Ok((fill.at, Some(fill)))
            })
            .await?;
        Ok(FillHistory {
            fills,
            // more fills may share the oldest one's time
            complete_from: cut.map_or(since, |t| t + 1),
        })
    }

    async fn funding_payments(&self, owner: &Pubkey, since: i64) -> Result<Vec<FundingPayment>> {
        self.history(&format!("/trader/{owner}/funding-history"), since, |r| {
            rest::funding_payment(r).map(|f| (f.at, Some(f)))
        })
        .await
    }

    async fn transfers(&self, owner: &Pubkey, since: i64) -> Result<Vec<Transfer>> {
        let path = format!("/v1/users/{owner}/collateral-history-v2");
        self.history(&path, since, |r| {
            rest::transfer(r).map(|t| (t.as_ref().map_or(i64::MAX, |t| t.at), t))
        })
        .await
    }

    /// Journal (persisted before send) -> signature status; ids missing from the journal are
    /// looked up in recent trader-PDA history. `Ok(None)` only when the blockhash expired and
    /// repeated status checks show no trace; anything uncheckable is `Error::Unknown`.
    async fn order_status(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        self.order_status_inner(owner, client_id)
            .await
            .map_err(|e| match e {
                Error::Unknown(_) => e,
                e => Error::Unknown(e.to_string()),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::tests::FakeSigner;
    use desk_model::{Size, TimeInForce};

    /// Nothing reachable: every check must come back Unknown, never Ok(None).
    fn offline() -> Phoenix {
        Phoenix::new(Config {
            api_url: "http://127.0.0.1:9".into(),
            rpc_url: "http://127.0.0.1:9".into(),
            rest_rps: 100.0,
            ..Default::default()
        })
    }

    fn req(id: &str) -> OrderRequest {
        OrderRequest {
            client_id: id.into(),
            symbol: "SOL".into(),
            side: OrderSide::Buy,
            outcome: None,
            kind: OrderKind::Limit {
                price: Decimal::from(61),
                tif: TimeInForce::Gtc,
            },
            size: Size::Base(Decimal::ONE),
            reduce_only: false,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        }
    }

    #[tokio::test]
    async fn candles_reject_1s() {
        let e = offline().candles("SOL", "1s", 0, 60).await.unwrap_err();
        assert!(
            matches!(&e, Error::Rejected { code, .. } if code == "bad_interval"),
            "{e:?}"
        );
    }

    #[test]
    fn cancels_are_split_into_txs() {
        let order = |symbol: &str, n: u64| OpenOrder {
            venue: VenueId::Phoenix,
            symbol: symbol.into(),
            side: OrderSide::Buy,
            outcome: None,
            price: Some(1.0),
            size: 1.0,
            status: desk_model::OrderStatus::Open,
            order_type: Default::default(),
            trigger_price: None,
            reduce_only: false,
            terms: None,
            venue_order_id: format!("6107:{n}"),
            client_id: None,
            created_at: None,
        };
        assert!(cancel_packs(&[]).is_empty());
        let one_market: Vec<_> = (0..20).map(|n| order("SOL", n)).collect();
        let sizes = |packs: &[BTreeMap<&str, Vec<String>>]| -> Vec<Vec<usize>> {
            packs
                .iter()
                .map(|p| p.values().map(Vec::len).collect())
                .collect()
        };
        let packs = cancel_packs(&one_market);
        assert_eq!(sizes(&packs), [vec![16], vec![4]]);
        let many: Vec<_> = (0..25)
            .map(|n| order(["A", "B", "C", "D", "E"][n % 5], n as u64))
            .collect();
        assert_eq!(sizes(&cancel_packs(&many)), [vec![5, 5, 5, 1], vec![4, 5]]);
        // the widest pack fits one packet, each market with its own accounts
        let ixs: Vec<_> = (cancel_packs(&many)[0].values().enumerate())
            .map(|(i, ids)| {
                let mut m = tx::tests::sol_market();
                m.market_pubkey = Pubkey([i as u8 + 1; 32]).to_string();
                m.spline_pubkey = Pubkey([i as u8 + 9; 32]).to_string();
                tx::cancel_ix(&m, &tx::tests::keys(), tx::spk(&ME), ids).unwrap()
            })
            .collect();
        let full = tx::with_budget(tx::MAX_CU, 1, &ixs);
        let m = tx::compile(&tx::spk(&ME), &full, solana_hash::Hash::default()).unwrap();
        let size = tx::wire(&[[0u8; 64]], &tx::message_bytes(&m)).len();
        assert!(size <= tx::MAX_TX_BYTES, "{size} bytes");
    }

    const ME: Pubkey = Pubkey([7; 32]);

    #[tokio::test]
    async fn hilo_cache_fills_and_goes_stale() {
        let p = offline();
        let want = ["SOL".to_string()];
        assert_eq!(p.hilo.stale(&want).as_deref(), Some("SOL"));
        // Failed fetch is cached: no hammering until HILO_EVERY.
        assert!(p.refresh_hilo("SOL".into()).await.is_err());
        assert_eq!(p.hilo.stale(&want), None);
        p.hilo.put(
            "SOL".into(),
            Some(&[Candle {
                time: 0,
                open: 65.0,
                high: 70.0,
                low: 60.0,
                close: 65.0,
                volume: 0.0,
            }]),
        );
        let mut t = ws::StatsRow {
            symbol: "SOL".into(),
            timestamp: 1,
            mark_price: 75.0,
            oracle_price: 0.0,
            prev_day_mark_price: 70.0,
            day_volume_usd: 0.0,
            open_interest: 0.0,
            current_funding_rate: 0.0,
            eight_hour_funding_rate: 0.0,
        }
        .to_ticker();
        p.hilo.fill("SOL", &mut t);
        assert_eq!(
            (t.high24h, t.low24h, t.open_interest_usd),
            (Some(75.0), Some(60.0), None)
        );
    }

    #[tokio::test]
    async fn fills_page_back_to_since_and_say_what_was_not_reached() {
        // the stub sees no path, so every page has the same rows and never ends
        let row = |id: &str, at: &str| {
            json!({"fillId": id, "marketSymbol": "SOL", "timestamp": at, "slot": 1,
                "eventIndex": 0, "baseLotsDelta": "1", "price": "140", "fees": "0.1",
                "realizedPnl": "1"})
        };
        let page =
            |rows: serde_json::Value| json!({"data": rows, "nextCursor": "c", "hasMore": true});
        let rows = json!([
            row("b", "1970-01-01T00:00:02Z"),
            row("a", "1970-01-01T00:00:01Z")
        ]);
        let at = async |body: serde_json::Value| {
            Phoenix::new(Config {
                api_url: fake_http(move |_| body.clone()).await,
                rest_rps: 100_000.0,
                ..Config::default()
            })
        };
        let owner = Pubkey([1; 32]);
        let p = at(page(rows)).await;
        let h = p.fills_since(&owner, 1500).await.unwrap();
        assert_eq!((h.fills.len(), h.complete_from), (1, 1500));
        let h = p.fills_since(&owner, 0).await.unwrap();
        assert_eq!(h.complete_from, 1001, "more than Desk reads");
        let mut bad = row("a", "1970-01-01T00:00:01Z");
        bad["price"] = json!("?");
        let p = at(page(json!([bad]))).await;
        assert!(
            p.fills_since(&owner, 0).await.is_err(),
            "never a silent hole"
        );
    }

    /// JSON-RPC stub: getBalance = 1 SOL; simulateTransaction = `sim` result value.
    async fn fake_rpc(sim: serde_json::Value) -> String {
        fake_http(move |body| {
            let value = match body.contains("getBalance") {
                true => json!(1_000_000_000u64),
                false => sim.clone(),
            };
            json!({"jsonrpc": "2.0", "id": 1, "result": {"value": value}})
        })
        .await
    }

    async fn fake_http(answer: impl Fn(&str) -> serde_json::Value + Send + 'static) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let body = loop {
                    let n = c.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let t = String::from_utf8_lossy(&buf).to_string();
                    if let Some((head, body)) = t.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .find_map(|h| {
                                h.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if body.len() >= len || n == 0 {
                            break body.to_string();
                        }
                    }
                };
                let out = answer(&body).to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}",
                    out.len()
                );
                let _ = c.write_all(resp.as_bytes()).await;
            }
        });
        url
    }

    struct CountingSigner(FakeSigner, std::sync::atomic::AtomicUsize);

    #[async_trait]
    impl Signer for CountingSigner {
        fn pubkey(&self) -> Pubkey {
            self.0.pubkey()
        }
        async fn sign(&self, m: &[u8], p: SignPurpose) -> Result<desk_model::Signature> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.0.sign(m, p).await
        }
    }

    async fn funds_rig(sim: serde_json::Value) -> Phoenix {
        let p = Phoenix::new(Config {
            api_url: "http://127.0.0.1:9".into(),
            rpc_url: fake_rpc(sim).await,
            ..Default::default()
        });
        *p.meta.lock().await = Some(Arc::new(Meta {
            markets: HashMap::new(),
            keys: tx::tests::keys(),
        }));
        p
    }

    /// Adding to a position with a new stop must not leave the old stop behind it.
    #[tokio::test]
    async fn an_entry_with_a_stop_replaces_the_old_one_after_the_fill() {
        let b64 = base64::engine::general_purpose::STANDARD;
        let m = tx::tests::sol_market();
        let held = tx::tests::conditional_account(&[(1, tx::asset_id(&m).unwrap(), true, true)]);
        let held = b64.encode(held);
        let simulated: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let (log, program) = (
            simulated.clone(),
            tx::tests::keys().perp_asset_map.to_string(),
        );
        let url = fake_http(move |body| {
            if body.contains("executionDirection") {
                assert!(body.contains("less_than"), "only the stop: {body}");
                return json!([{"programId": program, "keys": [], "data": [42]}]);
            }
            let result = if body.contains("getAccountInfo") {
                json!({"value": {"data": [held]}})
            } else if body.contains("simulateTransaction") {
                let v: serde_json::Value = serde_json::from_str(body).unwrap();
                let sent = v["params"][0].as_str().unwrap().to_owned();
                log.lock().unwrap().push(sent);
                json!({"value": {"err": "stop here"}})
            } else {
                json!(1)
            };
            json!({"jsonrpc": "2.0", "id": 1, "result": result})
        })
        .await;
        let p = Phoenix::new(Config {
            api_url: url.clone(),
            rpc_url: url,
            rest_rps: 100.0,
            ..Default::default()
        });
        *p.meta.lock().await = Some(Arc::new(Meta {
            markets: HashMap::from([(m.symbol.clone(), m)]),
            keys: tx::tests::keys(),
        }));
        let mut r = req("0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b");
        r.kind = OrderKind::Limit {
            price: Decimal::from(61),
            tif: TimeInForce::Ioc,
        };
        r.stop_loss = Some(TpSl {
            trigger_price: Decimal::from(40),
            limit_price: None,
        });
        p.place_order(&r, &FakeSigner::new()).await.unwrap_err();
        let sent = simulated.lock().unwrap()[0].clone();
        let sent: solana_transaction::versioned::VersionedTransaction =
            wincode::deserialize(&b64.decode(sent).unwrap()).unwrap();
        let ixs = sent.message.instructions();
        let coid = tx::client_order_id(&r.client_id).to_le_bytes();
        let fill = ixs
            .iter()
            .position(|i| i.data.windows(16).any(|w| w == coid));
        let cancel = ixs.iter().position(|i| i.data == [42]);
        assert!(fill.is_some() && fill < cancel && cancel < Some(ixs.len() - 1));
    }

    /// Part-filled limit with its own stop: the filled part's stop moves to the position in the
    /// cancel's tx. One that hasn't filled is only cancelled.
    #[tokio::test]
    async fn cancelling_a_part_filled_limit_keeps_its_stop() {
        for (left, is_kept) in [("60", true), ("100", false)] {
            let b64 = base64::engine::general_purpose::STANDARD;
            let m = tx::tests::sol_market();
            let asset = tx::asset_id(&m).unwrap();
            let mut data = tx::tests::conditional_account(&[(1, asset, false, true)]);
            tx::tests::attach(&mut data, 1, (6107, 9), 5500);
            let own = tx::attached_legs(&data, asset, "6107:9").unwrap().unwrap();
            assert!(tx::attached_legs(&data, asset, "6107:8").unwrap().is_none());
            let held = b64.encode(data);
            let state = json!({"snapshot":{"capabilities":{"state":"active"},"subaccounts":[{
                "subaccountIndex":0,"collateral":"0",
                "positions":[{"symbol":m.symbol,"basePositionLots":"140","entryPriceUsd":"1","virtualQuotePositionLots":"0"}],
                "orders":[{"symbol":m.symbol,"orders":[{"orderSequenceNumber":"9","side":"bid","priceTicks":"6107",
                    "sizeRemainingLots":left,"initialSizeLots":"100"}]}]}]}});
            let simulated: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
            let (log, program) = (
                simulated.clone(),
                tx::tests::keys().perp_asset_map.to_string(),
            );
            let url = fake_http(move |body| {
                if body.is_empty() {
                    return state.clone();
                }
                if body.contains("executionDirection") {
                    return json!([{"programId": program, "keys": [], "data": [42]}]);
                }
                let result = if body.contains("getAccountInfo") {
                    json!({"value": {"data": [held]}})
                } else if body.contains("simulateTransaction") {
                    let v: serde_json::Value = serde_json::from_str(body).unwrap();
                    let sent = v["params"][0].as_str().unwrap().to_owned();
                    log.lock().unwrap().push(sent);
                    json!({"value": {"err": "stop here"}})
                } else {
                    json!(1)
                };
                json!({"jsonrpc": "2.0", "id": 1, "result": result})
            })
            .await;
            let p = Phoenix::new(Config {
                api_url: url.clone(),
                rpc_url: url,
                rest_rps: 100.0,
                ..Default::default()
            });
            let signer = FakeSigner::new();
            let authority = tx::spk(&signer.pubkey());
            let stop = tx::position_tpsl_ix(&m, &tx::tests::keys(), authority, own.pair, Some(40));
            *p.meta.lock().await = Some(Arc::new(Meta {
                markets: HashMap::from([(m.symbol.clone(), m.clone())]),
                keys: tx::tests::keys(),
            }));
            let e = p.cancel_order(&m.symbol, "6107:9", &signer).await;
            assert_eq!(e.unwrap_err().to_string().contains("Remove those"), is_kept);
            let sent = simulated.lock().unwrap()[0].clone();
            let sent: solana_transaction::versioned::VersionedTransaction =
                wincode::deserialize(&b64.decode(sent).unwrap()).unwrap();
            let ixs = sent.message.instructions();
            let at = |data: &[u8]| ixs.iter().position(|i| i.data == data);
            let (stop, old) = (at(&stop.unwrap().data), at(&[42]));
            assert_eq!((stop.is_some(), old.is_some()), (is_kept, is_kept));
            if is_kept {
                assert!(stop < old && old < Some(ixs.len() - 1));
            }
        }
    }

    #[tokio::test]
    async fn funds_guards_fail_before_touch_id() {
        let s = CountingSigner(FakeSigner::new(), Default::default());
        let code = |r: Result<String>| match r {
            Err(Error::Rejected { code, .. }) => code,
            r => panic!("{r:?}"),
        };
        // Simulation drains 0.05 SOL from a USDC deposit: over the bound.
        let p = funds_rig(json!({"err": null, "accounts": [{"lamports": 950_000_000u64}]})).await;
        let one = Decimal::ONE;
        assert_eq!(
            code(p.move_funds(true, "USDC", one, &s).await),
            "funds_unsafe"
        );
        // Program error in simulation, bad asset, bad amount: all before signing.
        let p = funds_rig(json!({"err": {"InstructionError": [0, "InvalidArgument"]}})).await;
        assert!(p.move_funds(false, "USDC", one, &s).await.is_err());
        assert_eq!(
            code(p.move_funds(true, "BTC", one, &s).await),
            "unsupported_asset"
        );
        assert_eq!(
            code(p.move_funds(true, "USDC", Decimal::ZERO, &s).await),
            "bad_amount"
        );
        assert_eq!(s.1.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// The check runs with the most the fee can be, so a wallet that can pay the real one must
    /// not be refused for it.
    #[tokio::test]
    async fn a_wallet_short_of_the_highest_fee_is_checked_with_the_real_one() {
        let tries: Arc<std::sync::atomic::AtomicUsize> = Default::default();
        let seen = tries.clone();
        let url = fake_http(move |body| {
            let result = match body {
                b if b.contains("getPriorityFeeEstimate") => json!({"priorityFeeEstimate": 5e3}),
                b if b.contains("simulateTransaction") => {
                    match seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                        0 => json!({"value": {"err": "InsufficientFundsForFee"}}),
                        _ => json!({"value": {"err": null, "unitsConsumed": 7}}),
                    }
                }
                _ => json!(null),
            };
            json!({"jsonrpc": "2.0", "id": 1, "result": result})
        })
        .await;
        let p = Phoenix::new(Config {
            rpc_url: url,
            ..Default::default()
        });
        assert_eq!(p.simulate(&[], &ME).await.unwrap(), (7, 5_000));
        assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// Live 2026-12-08: deposit from a never-activated wallet fails as InvalidAccountData; the
    /// log line is what says "activate first".
    #[tokio::test]
    async fn unactivated_wallet_deposit_is_not_onboarded() {
        let s = CountingSigner(FakeSigner::new(), Default::default());
        let p = funds_rig(json!({
            "err": {"InstructionError": [4, "InvalidAccountData"]},
            "logs": ["Program log: Phoenix Eternal: DepositFunds", "Program log: DynamicTrader header is too small"],
        }))
        .await;
        let r = p.move_funds(true, "USDC", Decimal::ONE, &s).await;
        assert!(matches!(r, Err(Error::NotOnboarded)), "{r:?}");
        assert_eq!(s.1.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn order_status_never_says_dead_without_proof() {
        let p = offline();
        let owner = Pubkey([3; 32]);
        // Unknown id (e.g. after restart without journal): chain unreachable -> Unknown.
        assert!(matches!(
            p.order_status(&owner, "x").await,
            Err(Error::Unknown(_))
        ));
        // Claimed but not yet signed (Touch ID pending) -> Unknown.
        p.journal.claim("y", "SOL").await.unwrap();
        assert!(matches!(
            p.order_status(&owner, "y").await,
            Err(Error::Unknown(_))
        ));
        // Signed + journaled, RPC down -> Unknown.
        p.journal.record("y", "sig", 1, 1).await.unwrap();
        assert!(matches!(
            p.order_status(&owner, "y").await,
            Err(Error::Unknown(_))
        ));
    }

    #[test]
    fn a_market_with_bad_units_is_left_out() {
        let mut bad = tx::tests::sol_market();
        (bad.symbol, bad.tick_size) = ("BAD".into(), 0);
        let kept = usable(vec![bad, tx::tests::sol_market()]);
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["SOL"]);
    }

    #[tokio::test]
    async fn in_flight_client_id_blocks_second_place() {
        let p = offline();
        let s = FakeSigner::new();
        p.journal.claim("dup", "SOL").await.unwrap(); // first place_order is mid-signing
        let e = p.place_order(&req("dup"), &s).await.unwrap_err();
        assert!(
            matches!(e, Error::Rejected { ref code, .. } if code == "duplicate_client_id"),
            "{e:?}"
        );
        // A place that fails before signing frees its id for a retry.
        assert!(p.place_order(&req("fresh"), &s).await.is_err());
        assert!(p.journal.get("fresh").await.is_none());
    }

    #[tokio::test]
    async fn declined_touch_id_stops_the_remaining_packs() {
        let reqs: Vec<OrderRequest> = (0..6).map(|i| req(&format!("r{i}"))).collect();
        let mut packs = 0;
        let out = in_packs(&reqs, tx::MAX_ORDERS_PER_TX, |chunk| {
            packs += 1;
            let n = packs;
            async move {
                chunk
                    .iter()
                    .map(|_| match n {
                        2 => Err(Error::Signer("cancelled".into())),
                        _ => Err(Error::Other("sent".into())),
                    })
                    .collect()
            }
        })
        .await;
        assert_eq!(packs, 2, "pack 3 never prompts");
        assert_eq!(out.len(), 6);
        let declined = out
            .iter()
            .filter(|r| matches!(r, Err(Error::Signer(_))))
            .count();
        assert_eq!(declined, 6 - tx::MAX_ORDERS_PER_TX);
    }

    #[tokio::test]
    async fn batch_results_follow_request_order_and_keep_foreign_claims() {
        let p = offline();
        let s = FakeSigner::new();
        p.journal.claim("busy", "SOL").await.unwrap();
        let out = p.place_orders(&[req("a"), req("busy"), req("b")], &s).await;
        assert_eq!(out.len(), 3);
        assert!(
            matches!(&out[1], Err(Error::Rejected { code, .. }) if code == "duplicate_client_id"),
            "{:?}",
            out[1]
        );
        assert!(out[0].is_err() && out[2].is_err(), "offline: nothing built");
        // The other place_order's claim survives; ours is released for a retry.
        assert!(p.journal.get("busy").await.is_some());
        assert!(p.journal.get("a").await.is_none());
        assert!(p.journal.get("b").await.is_none());
    }
}
