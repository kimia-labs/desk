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
pub mod rest;
pub mod tx;
pub mod units;
pub mod ws;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use desk_model::{
    Book, Candle, Error, Event, Market, OrderKind, OrderRequest, OrderResult, OrderSide, Pubkey,
    Result, SignPurpose, Signer, Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use serde_json::json;
use solana_instruction::Instruction;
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
        }
    }
}

struct Meta {
    markets: HashMap<String, ApiMarket>,
    keys: Keys,
}

/// What we sent per client id, for `order_status`.
#[derive(Debug, Clone)]
struct Sent {
    sig: String,
    symbol: String,
    last_valid: u64,
    lots: u64,
}

pub struct Phoenix {
    pub cfg: Config,
    http: Http,
    rpc: Rpc,
    pub auth: auth::Auth,
    meta: Mutex<Option<Arc<Meta>>>,
    sent: Mutex<HashMap<String, Sent>>,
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
            sent: Mutex::new(HashMap::new()),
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
        let m = meta.markets.get(symbol).cloned().ok_or_else(|| reject("unknown_symbol", symbol))?;
        Ok((m, meta.keys.clone()))
    }

    pub(crate) async fn units(&self, symbol: &str) -> Option<Units> {
        self.meta().await.ok()?.markets.get(symbol).map(ApiMarket::units)
    }

    /// Exchange account keys, for the collateral builders in [`tx`].
    pub async fn keys(&self) -> Result<Keys> {
        Ok(self.meta().await?.keys.clone())
    }

    pub(crate) async fn fetch_account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        let st: TraderStateResponse = match self.http.get(&format!("/v1/trader/state/{owner}?traderPdaIndex=0")).await {
            Err(Error::Http { status: 404, .. }) => return Err(Error::NotOnboarded),
            r => r?,
        };
        let meta = self.meta().await?;
        let units = meta.markets.iter().map(|(k, m)| (k.clone(), m.units())).collect();
        rest::account_to_model(&st, &units)
    }

    /// Simulate (CU + early program-error check, before any Touch ID), sign, send, confirm.
    /// `on_signed(sig, last_valid_block_height)` runs before the first send.
    pub async fn submit(
        &self,
        ixs: &[Instruction],
        signer: &dyn Signer,
        purpose: SignPurpose,
        on_signed: impl AsyncFnOnce(&str, u64),
    ) -> Result<(String, Landed)> {
        let pk = signer.pubkey();
        let payer = tx::spk(&pk);
        let (units, fee) = self.simulate(ixs, &pk).await?;
        // Fresh blockhash after simulation so the signed tx has the full ~60–90 s window.
        let (bh, last_valid) = self.rpc.latest_blockhash().await?;
        let full = tx::with_budget(tx::cu_limit(units), fee, ixs);
        let m = tx::compile(&payer, &full, bh)?;
        let (wire, sig) = tx::sign_message(&m, signer, purpose).await?;
        on_signed(&sig, last_valid).await;
        match tx::send_and_confirm(&self.rpc, &wire, &sig, last_valid, self.cfg.confirm_timeout).await? {
            Landed::Failed(e) => Err(tx::map_tx_error(&e, &full)),
            Landed::Expired => Err(reject("expired", format!("{sig} never landed (blockhash expired)"))),
            Landed::Ok => Ok((sig, Landed::Ok)),
        }
    }

    /// Read-only pre-trade check: build the order for `authority` and simulate it unsigned.
    /// Returns compute units, or the mapped program error. Never signs or sends.
    pub async fn simulate_order(&self, req: &OrderRequest, authority: &Pubkey) -> Result<u64> {
        let plan = self.build_order(req, authority).await?;
        self.simulate(&[plan.ix], authority).await.map(|(cu, _)| cu)
    }

    /// Market orders need a reference price (best opposite level); taking orders get a
    /// `last_valid_slot` so a late-landing tx can't fill at a stale price.
    async fn build_order(&self, req: &OrderRequest, authority: &Pubkey) -> Result<tx::OrderPlan> {
        let (m, keys) = self.market(&req.symbol).await?;
        let (ref_ticks, taking) = match req.kind {
            OrderKind::Market { .. } => {
                let b = self.book(&req.symbol).await?;
                let side = if req.side == OrderSide::Buy { &b.asks } else { &b.bids };
                (side.first().and_then(|l| m.units().f64_to_ticks(l.price)), true)
            }
            OrderKind::Limit { tif, .. } => (None, tif == desk_model::TimeInForce::Ioc),
        };
        let last_valid_slot = match taking {
            true => Some(self.rpc.slot().await? + self.cfg.order_slot_window),
            false => None,
        };
        tx::order_ix(req, &m, &keys, tx::spk(authority), ref_ticks, last_valid_slot)
    }

    /// (units consumed, priority fee) for `ixs` paid by `payer`, unsigned.
    async fn simulate(&self, ixs: &[Instruction], payer: &Pubkey) -> Result<(u64, u64)> {
        let fee = self.rpc.priority_fee(&tx::writable_accounts(ixs), self.cfg.priority_fee_cap).await;
        let probe = tx::with_budget(tx::MAX_CU, fee, ixs);
        // Blockhash is replaced by the RPC (replaceRecentBlockhash).
        let m = tx::compile(&tx::spk(payer), &probe, solana_hash::Hash::default())?;
        let unsigned = tx::wire(&vec![[0u8; 64]; m.header.num_required_signatures as usize], &tx::message_bytes(&m));
        let (err, units, logs) = self.rpc.simulate(&unsigned).await?;
        if let Some(err) = err {
            tracing::info!(?logs, "phoenix simulation failed");
            return Err(tx::map_tx_error(&err, &probe));
        }
        Ok((units.unwrap_or(tx::MAX_CU as u64), fee))
    }

    /// Fill/rest outcome from the confirmed tx's Phoenix events. getTransaction can lag
    /// confirmation briefly, so retry a few times before giving up.
    async fn result_from_chain(&self, s: &Sent, client_id: &str) -> Result<OrderResult> {
        let u = self.units(&s.symbol).await.ok_or_else(|| reject("unknown_symbol", &s.symbol))?;
        for _ in 0..5 {
            match self.rpc.transaction(&s.sig).await {
                Ok(v) if !v.is_null() => {
                    if let Some(err) = v["meta"]["err"].as_object() {
                        return Ok(rejected(client_id, &s.sig, &serde_json::Value::Object(err.clone()).to_string()));
                    }
                    let f = tx::parse_fills(&v, tx::client_order_id(client_id))
                        .map_err(|e| Error::Unknown(format!("{} landed, events unreadable: {e}", s.sig)))?;
                    return Ok(tx::fills_to_result(&f, &u, s.lots, client_id, &s.sig));
                }
                _ => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
        Err(Error::Unknown(format!("{}: landed but tx not readable yet", s.sig)))
    }

    // ---------- onboarding (no-referral path) ----------

    /// Read-only: asks Phoenix for the register instructions and compiles them with a fresh
    /// blockhash. Safe to call for any pubkey.
    pub async fn build_register_tx(&self, authority: &Pubkey) -> Result<RegisterTx> {
        let pk = authority.to_string();
        let resp: tx::BuildRegisterResp = self
            .http
            .post("/v1/exchange/build-register-ixs", &json!({"traderAuthority": pk, "txFeePayer": pk}), None)
            .await?;
        let ixs = resp.instructions.iter().map(tx::api_ix).collect::<Result<Vec<_>>>()?;
        let (bh, last_valid) = self.rpc.latest_blockhash().await?;
        Ok(RegisterTx { message: tx::compile(&tx::spk(authority), &ixs, bh)?, trader_pda: resp.trader_pda, last_valid })
    }

    /// STATE-CHANGING (user pays ~0.04 SOL rent): sign (Approve), hand to Phoenix which adds the
    /// onboarder signature and submits, then confirm. Returns the tx signature.
    pub async fn register(&self, signer: &dyn Signer) -> Result<String> {
        let pk = signer.pubkey();
        let r = self.build_register_tx(&pk).await?;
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
        let resp: Resp = self.http.post("/v1/exchange/send-register-ixs", &body, None).await?;
        // Phoenix submitted it; we only poll (rebroadcasting our partial tx would be invalid).
        match tx::confirm_only(&self.rpc, &resp.signature, r.last_valid, self.cfg.confirm_timeout).await? {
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
        ws::snapshot_tickers(&self.cfg.ws_url).await
    }

    async fn book(&self, symbol: &str) -> Result<Book> {
        let u = self.market(symbol).await?.0.units();
        let b: ApiBook = self.http.get(&format!("/v1/view/orderbook/{symbol}")).await?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        Ok(rest::book_to_model(&b.bids, &b.asks, &u, now))
    }

    async fn candles(&self, symbol: &str, interval: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        rest::check_interval(interval)?;
        let c: Vec<ApiCandle> = self
            .http
            .get(&format!(
                "/v1/candles/{symbol}?timeframe={interval}&startTime={}&endTime={}&limit=2500",
                from * 1000,
                to * 1000
            ))
            .await?;
        let mut v: Vec<Candle> = c.iter().map(|c| c.to_model(1000)).filter(|c| c.time >= from && c.time <= to).collect();
        v.sort_by_key(|c| c.time);
        Ok(v)
    }

    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount> {
        self.fetch_account(owner).await
    }

    async fn run(&self, subs: watch::Receiver<Vec<Subscription>>, tx: mpsc::Sender<Event>) -> Result<()> {
        ws::run(self, subs, tx).await
    }

    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        if self.sent.lock().await.contains_key(&req.client_id) {
            return Err(reject("duplicate_client_id", &req.client_id));
        }
        let plan = self.build_order(req, &signer.pubkey()).await?;
        let (sig, _) = self
            .submit(&[plan.ix], signer, SignPurpose::Trade, async |sig: &str, last_valid: u64| {
                let s = Sent { sig: sig.into(), symbol: req.symbol.clone(), last_valid, lots: plan.lots };
                self.sent.lock().await.insert(req.client_id.clone(), s);
            })
            .await?;
        let s = Sent { sig, symbol: req.symbol.clone(), last_valid: 0, lots: plan.lots };
        self.result_from_chain(&s, &req.client_id).await
    }

    async fn cancel_order(&self, symbol: &str, venue_order_id: &str, signer: &dyn Signer) -> Result<()> {
        let (m, keys) = self.market(symbol).await?;
        let ix = tx::cancel_ix(&m, &keys, tx::spk(&signer.pubkey()), venue_order_id)?;
        self.submit(&[ix], signer, SignPurpose::Trade, async |_: &str, _: u64| {}).await.map(|_| ())
    }

    /// Client ids are not in trader state; we map client id -> tx signature locally and read the
    /// outcome from the tx's events. Unknown here = this process never sent it.
    async fn order_status(&self, _owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let Some(s) = self.sent.lock().await.get(client_id).cloned() else { return Ok(None) };
        match self.rpc.status(&s.sig).await? {
            Some(_) => self.result_from_chain(&s, client_id).await.map(Some),
            None if self.rpc.block_height().await? > s.last_valid => Ok(None),
            None => Err(Error::Unknown(format!("{} still pending", s.sig))),
        }
    }
}
