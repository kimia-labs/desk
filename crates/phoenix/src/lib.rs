//! Phoenix perps (Ellipsis Labs "Rise") venue for Desk.
//!
//! - Instructions come from the pinned `phoenix-rise` SDK (`ix` + `events`); prices/sizes are
//!   converted Decimal -> ticks/lots here, never through the SDK's f64 tickets.
//! - REST is rate-limited (~2 rps default) and only used for bootstrap/reconcile; live data is WS.
//! - Txs: v0, compute budget from simulation ×1.2, priority fee from Helius
//!   `getPriorityFeeEstimate` (fallback `getRecentPrioritizationFees` p75), capped.
//! - `venue_order_id` = "{price_ticks}:{order_sequence_number}".
//! - Cross-margin subaccount 0 of trader PDA index 0 only (the only activatable one while gated).

pub mod auth;
pub mod journal;
pub mod rest;
pub mod tx;
pub mod units;
pub mod ws;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use desk_model::{
    Book, Candle, Error, Event, Fill, FundingRate, Market, OrderKind, OrderRequest, OrderResult,
    OrderSide, Pubkey, Result, Side, SignPurpose, Signer, Subscription, Ticker, TpSl, Venue,
    VenueAccount, VenueId,
};
use phoenix_rise::ix::prelude::Direction;
use serde_json::json;
pub use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey as SPubkey;
use tokio::sync::{Mutex, mpsc, watch};

use crate::rest::{ApiBook, ApiCandle, ApiMarket, ExchangeKeys, Http, TraderStateResponse};
use crate::tx::{Keys, Landed, Rpc};
use crate::units::{Units, reject};

#[derive(Debug, Clone)]
pub struct Config {
    pub api_url: String,
    pub ws_url: String,
    /// User-provided (e.g. Helius). Never hardcode a keyed URL.
    pub rpc_url: String,
    /// REST requests per second (anonymous budget is ~2–4 per IP).
    pub rest_rps: f64,
    /// Max priority fee, µlamports per CU.
    pub priority_fee_cap: u64,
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
            priority_fee_cap: 200_000,
            confirm_timeout: Duration::from_secs(60),
            order_slot_window: 150,
            state_dir: None,
        }
    }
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

/// ponytail: cancel_all ixs per tx not measured against CU/account limits; 4 is conservative.
const MAX_CANCEL_ALL_PER_TX: usize = 4;

const FILLS_PAGE: u32 = 100;

pub struct Phoenix {
    pub cfg: Config,
    http: Http,
    rpc: Rpc,
    pub auth: auth::Auth,
    meta: Mutex<Option<Arc<Meta>>>,
    journal: journal::Journal,
    /// Stats feed has no 24h high/low; filled from 1h candles.
    pub(crate) hilo: desk_model::HiLoCache,
}

/// Unsigned register tx: payer = authority, plus Phoenix's onboarder signature slot (left empty).
pub struct RegisterTx {
    pub message: solana_message::v0::Message,
    pub trader_pda: String,
    pub last_valid: u64,
}

impl Phoenix {
    pub fn new(cfg: Config) -> Self {
        Self {
            http: Http::new(&cfg.api_url, cfg.rest_rps),
            rpc: Rpc::new(&cfg.rpc_url),
            auth: auth::Auth::default(),
            meta: Mutex::new(None),
            hilo: Default::default(),
            journal: journal::Journal::open(cfg.state_dir.as_deref()),
            cfg,
        }
    }

    async fn load_meta(&self) -> Result<Arc<Meta>> {
        let list: Vec<ApiMarket> = self.http.get("/v1/view/exchange/markets").await?;
        let keys: ExchangeKeys = self.http.get("/v1/view/exchange/keys").await?;
        let m = Arc::new(Meta {
            markets: list.into_iter().map(|m| (m.symbol.clone(), m)).collect(),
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

    pub(crate) async fn fetch_account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        let st: TraderStateResponse = match self
            .http
            .get(&format!("/v1/trader/state/{owner}?traderPdaIndex=0"))
            .await
        {
            Err(Error::Http { status: 404, .. }) => return Err(Error::NotOnboarded),
            r => r?,
        };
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
        let (units, fee) = self.simulate(ixs, &pk).await?;
        // Fresh blockhash after simulation so the signed tx has the full ~60–90 s window.
        let (bh, last_valid) = self.rpc.latest_blockhash().await?;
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

    async fn conditional_orders(&self, authority: &SPubkey) -> Result<Option<Vec<u8>>> {
        self.rpc
            .account_data(&tx::conditional_orders_address(authority)?)
            .await
    }

    /// Prepends the one-time conditional-orders account (rent) and bounds what the tx may
    /// take from the wallet before any Touch ID.
    async fn with_new_conditional_account(
        &self,
        mut ixs: Vec<Instruction>,
        authority: SPubkey,
    ) -> Result<Vec<Instruction>> {
        ixs.insert(0, tx::create_conditional_orders_ix(authority)?);
        let probe = tx::with_budget(tx::MAX_CU, 0, &ixs);
        let m = tx::compile(&authority, &probe, solana_hash::Hash::default())?;
        self.check_cost(
            &m,
            &authority,
            MAX_CONDITIONAL_ACCOUNT_LAMPORTS,
            "tpsl_unsafe",
        )
        .await?;
        Ok(ixs)
    }

    async fn ensure_conditional_account(
        &self,
        ixs: Vec<Instruction>,
        authority: SPubkey,
    ) -> Result<Vec<Instruction>> {
        match self.conditional_orders(&authority).await? {
            Some(_) => Ok(ixs),
            None => self.with_new_conditional_account(ixs, authority).await,
        }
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
        authority: SPubkey,
        direction: Direction,
    ) -> Result<Vec<Instruction>> {
        let none = || reject("not_found", format!("no TP/SL on {}", m.symbol));
        let data = self
            .conditional_orders(&authority)
            .await?
            .ok_or_else(none)?;
        let ixs = self
            .leg_cancel_ixs(m, authority, &data, &[direction])
            .await?;
        if ixs.is_empty() {
            return Err(none());
        }
        Ok(ixs)
    }

    /// Cancel ixs for every active leg on `m` in `directions`. Phoenix builds them from the
    /// direction (as its SDK examples do), so we never encode the on-chain leg flags ourselves.
    async fn leg_cancel_ixs(
        &self,
        m: &ApiMarket,
        authority: SPubkey,
        conditional_orders: &[u8],
        directions: &[Direction],
    ) -> Result<Vec<Instruction>> {
        let mut ixs = Vec::new();
        for leg in tx::active_legs(conditional_orders, tx::asset_id(m)?, directions)? {
            let built: Vec<tx::ApiIx> = self
                .http
                .post(
                    "/v1/ix/cancel-conditional-order",
                    &json!({
                        "authority": authority.to_string(),
                        "traderPdaIndex": 0,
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
        let (ref_ticks, taking) = match req.kind {
            OrderKind::Market { .. } => {
                let b = self.book(&req.symbol).await?;
                let side = if req.side == OrderSide::Buy {
                    &b.asks
                } else {
                    &b.bids
                };
                (
                    side.first().and_then(|l| m.units().f64_to_ticks(l.price)),
                    true,
                )
            }
            OrderKind::Limit { tif, .. } => (None, tif == desk_model::TimeInForce::Ioc),
            OrderKind::Stop { .. } => (None, false),
        };
        let last_valid_slot = match taking {
            true => Some(self.rpc.slot().await? + self.cfg.order_slot_window),
            false => None,
        };
        tx::order_ix(
            req,
            &m,
            &keys,
            tx::spk(authority),
            ref_ticks,
            last_valid_slot,
        )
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

    /// Every built order in one tx. The journal maps each client id to the tx before it's sent.
    async fn send_packed(
        &self,
        built: &[(&OrderRequest, &tx::OrderPlan)],
        signer: &dyn Signer,
    ) -> Result<String> {
        let mut ixs: Vec<Instruction> = built.iter().flat_map(|(_, p)| p.ixs()).collect();
        if built
            .iter()
            .any(|(r, _)| r.take_profit.is_some() || r.stop_loss.is_some())
        {
            ixs = self
                .ensure_conditional_account(ixs, tx::spk(&signer.pubkey()))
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
        Ok(sig)
    }

    /// One result per request, in order. A build failure is that order's alone; a tx failure
    /// (they land or fail together) is every built order's.
    async fn place_packed(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let authority = signer.pubkey();
        let mut plans = Vec::with_capacity(reqs.len());
        for req in reqs {
            plans.push(self.claim_and_build(req, &authority).await);
        }
        let built: Vec<(&OrderRequest, &tx::OrderPlan)> = reqs
            .iter()
            .zip(&plans)
            .filter_map(|(r, p)| Some((r, p.as_ref().ok()?)))
            .collect();
        let sent = match built.is_empty() {
            true => Err(Error::Other("no order could be built".into())),
            false => self.send_packed(&built, signer).await,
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
        let fee = self
            .rpc
            .priority_fee(&tx::writable_accounts(ixs), self.cfg.priority_fee_cap)
            .await;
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
        Ok((units.unwrap_or(tx::MAX_CU as u64), fee))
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
        for _ in 0..5 {
            match self.rpc.transaction(sig).await {
                Ok(v) if !v.is_null() => {
                    return self.result_from_tx(&v, sig, symbol, lots, client_id).await;
                }
                _ => tokio::time::sleep(Duration::from_secs(1)).await,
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

/// Places `reqs` in packs of `MAX_ORDERS_PER_TX`. Once the user declines Touch ID no later pack
/// is offered: they all fail with that error, so approving a later prompt can't leave a partial
/// batch.
async fn in_packs<'a, F, Fut>(reqs: &'a [OrderRequest], mut place: F) -> Vec<Result<OrderResult>>
where
    F: FnMut(&'a [OrderRequest]) -> Fut,
    Fut: std::future::Future<Output = Vec<Result<OrderResult>>>,
{
    let mut out = Vec::with_capacity(reqs.len());
    for chunk in reqs.chunks(tx::MAX_ORDERS_PER_TX) {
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
        self.place_packed(std::slice::from_ref(req), signer)
            .await
            .remove(0)
    }

    /// Up to `MAX_ORDERS_PER_TX` orders per tx: one Touch ID and one landing per chunk.
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        in_packs(reqs, |chunk| self.place_packed(chunk, signer)).await
    }

    async fn cancel_order(
        &self,
        symbol: &str,
        venue_order_id: &str,
        signer: &dyn Signer,
    ) -> Result<()> {
        let (m, keys) = self.market(symbol).await?;
        let authority = tx::spk(&signer.pubkey());
        let ixs = match tx::parse_conditional_order_id(venue_order_id)? {
            Some(direction) => self.tpsl_cancel_ixs(&m, authority, direction).await?,
            None => vec![tx::cancel_ix(&m, &keys, authority, venue_order_id)?],
        };
        self.submit_trade(&ixs, signer).await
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
        let authority = tx::spk(&signer.pubkey());
        let pair = tx::trigger_pair(take_profit, stop_loss, long, &m.units())?
            .ok_or_else(|| reject("local_tpsl", "no TP or SL given"))?;
        let place = tx::position_tpsl_ix(&m, &keys, authority, pair)?;
        let ixs = match self.conditional_orders(&authority).await? {
            Some(data) => {
                let replaced = [
                    pair.greater.map(|_| Direction::GreaterThan),
                    pair.less.map(|_| Direction::LessThan),
                ];
                let directions: Vec<Direction> = replaced.into_iter().flatten().collect();
                let mut ixs = self
                    .leg_cancel_ixs(&m, authority, &data, &directions)
                    .await?;
                ixs.push(place);
                ixs
            }
            None => {
                self.with_new_conditional_account(vec![place], authority)
                    .await?
            }
        };
        self.submit_trade(&ixs, signer).await
    }

    /// One `cancel_all` per market with resting orders; TP/SL legs are left alone.
    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        let acct = self.fetch_account(&signer.pubkey()).await?;
        let mut per_market: BTreeMap<String, u32> = BTreeMap::new();
        for o in &acct.open_orders {
            if o.order_type.is_trigger() || symbol.is_some_and(|s| s != o.symbol) {
                continue;
            }
            *per_market.entry(o.symbol.clone()).or_default() += 1;
        }
        let authority = tx::spk(&signer.pubkey());
        let mut ixs = Vec::with_capacity(per_market.len());
        for sym in per_market.keys() {
            let (m, keys) = self.market(sym).await?;
            ixs.push(tx::cancel_all_ix(&m, &keys, authority)?);
        }
        for chunk in ixs.chunks(MAX_CANCEL_ALL_PER_TX) {
            self.submit_trade(chunk, signer).await?;
        }
        Ok(per_market.values().sum())
    }

    async fn fills(&self, owner: &Pubkey) -> Result<Vec<Fill>> {
        let page: rest::TradeHistoryPage = self
            .http
            .get(&format!(
                "/v1/users/{owner}/trades_v2?traderPdaIndex=0&limit={FILLS_PAGE}"
            ))
            .await?;
        Ok(rest::trades_to_fills(&page))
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
    use desk_model::{Decimal, Size, TimeInForce};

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

    /// JSON-RPC stub: getBalance = 1 SOL; simulateTransaction = `sim` result value.
    async fn fake_rpc(sim: serde_json::Value) -> String {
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
                let value = if body.contains("getBalance") {
                    json!(1_000_000_000u64)
                } else {
                    sim.clone()
                };
                let out =
                    json!({"jsonrpc": "2.0", "id": 1, "result": {"value": value}}).to_string();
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
        let out = in_packs(&reqs, |chunk| {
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
