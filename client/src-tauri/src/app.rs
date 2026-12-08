//! App core: venues, wallet, unified desk, stream routing. Tauri-free so it is tested with fakes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_engine::{Accounts, merge_books};
use desk_model::{
    Book, Candle, Decimal, Desk, Error, Event, Fill, Market, OrderRequest, OrderResult,
    PredictionEvent, Pubkey, Result, Side, Signer, Subscription, Ticker, TpSl, Venue, VenueAccount,
    VenueId, VenueStatus,
};
use desk_signer::{KeySigner, Keystore, MAIN, PACIFICA_AGENT};
use tokio::sync::{mpsc, watch};

use crate::dto::{BookUpdate, BookVenue, SecurityMode, StreamEvent, Sub, WalletKind, WalletStatus};

/// Where stream events go (the UI's Channel).
pub type Sink = Box<dyn Fn(StreamEvent) + Send + Sync>;

/// Venue-specific one-time setup that is not on the `Venue` trait. Live impl in lib.rs.
#[async_trait]
pub trait Setup: Send + Sync {
    async fn phoenix_register(&self, main: &dyn Signer) -> Result<String>;
    /// Phoenix collateral in (`deposit`) or out; returns the tx signature.
    async fn phoenix_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: Decimal,
        main: &dyn Signer,
    ) -> Result<String>;
    async fn pacifica_bind_agent(&self, main: &dyn Signer, agent: &Pubkey) -> Result<()>;
    async fn pacifica_claim_access(&self, main: &dyn Signer, code: &str) -> Result<()>;
    async fn pacifica_withdraw(&self, main: &dyn Signer, amount: Decimal) -> Result<()>;
    /// Main account Pacifica orders go out for when signed by the agent key. None = sign as main.
    fn pacifica_main(&self, main: Option<Pubkey>);
    async fn jupiter_claim(&self, position: &str, main: &dyn Signer) -> Result<Option<String>>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Wallet {
    /// Main key or watch-only pubkey: the owner for account reads.
    pubkey: Option<Pubkey>,
    can_sign: bool,
    agent: Option<Pubkey>,
}

struct MergedBook {
    depth: usize,
    include: Option<Vec<VenueId>>,
    books: HashMap<VenueId, Book>,
}

pub const DEFAULT_DEPTH: usize = 50;
const SECURITY_FILE: &str = "security.json";
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// A run that lasted this long counts as healthy: backoff starts over.
const BACKOFF_RESET: Duration = Duration::from_secs(30);

pub struct App {
    venues: Vec<Arc<dyn Venue>>,
    setup: Box<dyn Setup>,
    keys: Keystore,
    data_dir: PathBuf,
    wallet: RwLock<Wallet>,
    accounts: Mutex<Accounts>,
    sink: RwLock<Option<Sink>>,
    subs: Mutex<Vec<Sub>>,
    routes: HashMap<VenueId, watch::Sender<Vec<Subscription>>>,
    /// Per merged symbol: latest book per venue.
    merged: Mutex<HashMap<String, MergedBook>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keychain calls block (and `export` shows Touch ID): keep them off the async workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Other(format!("task: {e}")))?
}

fn read_wallet(keys: &Keystore) -> Result<Wallet> {
    let pubkey = keys.pubkey(MAIN)?;
    let can_sign = pubkey.is_some() && keys.can_sign(MAIN)?;
    let agent = if can_sign {
        keys.pubkey(PACIFICA_AGENT)?
    } else {
        None
    };
    Ok(Wallet {
        pubkey,
        can_sign,
        agent,
    })
}

fn no_key_status(w: &Wallet) -> VenueStatus {
    if w.pubkey.is_some() {
        VenueStatus::Disconnected
    } else {
        VenueStatus::NeedsKey
    }
}

impl App {
    /// Reads the wallet and the saved Touch ID mode. Call `start` from inside the async runtime.
    pub fn new(
        venues: Vec<Arc<dyn Venue>>,
        setup: Box<dyn Setup>,
        keys: Keystore,
        data_dir: PathBuf,
    ) -> Arc<Self> {
        if let Ok(raw) = std::fs::read(data_dir.join(SECURITY_FILE)) {
            match serde_json::from_slice::<SecurityMode>(&raw).map(|m| keys.set_mode(m.into())) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "saved security mode rejected"),
                Err(e) => tracing::warn!(error = %e, "security.json unreadable"),
            }
        }
        let wallet = read_wallet(&keys).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "wallet read failed");
            Wallet::default()
        });
        setup.pacifica_main(wallet.agent.and(wallet.pubkey));
        let ids: Vec<VenueId> = venues.iter().map(|v| v.id()).collect();
        let app = Arc::new(Self {
            accounts: Mutex::new(Accounts::new(&ids, no_key_status(&wallet))),
            routes: ids.iter().map(|&v| (v, watch::channel(vec![]).0)).collect(),
            venues,
            setup,
            keys,
            data_dir,
            wallet: RwLock::new(wallet),
            sink: RwLock::new(None),
            subs: Mutex::new(vec![]),
            merged: Mutex::new(HashMap::new()),
        });
        app.route();
        app
    }

    /// Spawn each venue's `run` (restarted with backoff on error) and the event pump.
    pub fn start(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::channel(1024);
        for v in &self.venues {
            tokio::spawn(run_venue(
                v.clone(),
                self.routes[&v.id()].subscribe(),
                tx.clone(),
            ));
        }
        let app = self.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                app.on_event(ev);
            }
        });
    }

    /// Wipe unlocked keys (sleep, screen lock, quit).
    pub fn lock(&self) {
        self.keys.lock();
    }

    fn wallet(&self) -> Wallet {
        *self.wallet.read().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, ev: StreamEvent) {
        if let Some(sink) = &*self.sink.read().unwrap_or_else(|e| e.into_inner()) {
            sink(ev);
        }
    }

    // ---------- streams ----------

    /// New UI stream; replaces the previous one (page reload). Sends the current desk first.
    pub fn stream_open(&self, sink: Sink) {
        sink(StreamEvent::Desk(self.desk()));
        *self.sink.write().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    /// Full desired subscription set.
    pub fn stream_set(&self, subs: Vec<Sub>) {
        let mut want: HashMap<String, (usize, Option<Vec<VenueId>>)> = HashMap::new();
        for s in &subs {
            if let Sub::Book {
                venue: BookVenue::Merged(_),
                symbol,
                depth,
                venues,
            } = s
            {
                let e = want.entry(symbol.clone()).or_insert((0, Some(vec![])));
                e.0 = e.0.max(depth.map_or(DEFAULT_DEPTH, |d| d as usize));
                // ponytail: widgets on one symbol share a merged stream (max depth, union of
                // venues); the UI trims to each widget's own config.
                e.1 = match (e.1.take(), venues) {
                    (Some(mut all), Some(vs)) => {
                        all.extend(
                            vs.iter()
                                .filter(|v| !all.contains(v))
                                .copied()
                                .collect::<Vec<_>>(),
                        );
                        Some(all)
                    }
                    _ => None,
                };
            }
        }
        {
            let mut m = lock(&self.merged);
            m.retain(|k, _| want.contains_key(k));
            for (sym, (depth, include)) in want {
                let e = m.entry(sym).or_insert_with(|| MergedBook {
                    depth,
                    include: None,
                    books: HashMap::new(),
                });
                e.depth = depth;
                e.books
                    .retain(|v, _| include.as_ref().is_none_or(|l| l.contains(v)));
                e.include = include;
            }
        }
        *lock(&self.subs) = subs;
        self.route();
    }

    fn perp_venues(&self) -> impl Iterator<Item = VenueId> + '_ {
        self.venues
            .iter()
            .map(|v| v.id())
            .filter(|&v| v != VenueId::JupiterPredict)
    }

    /// Push each venue its desired set (UI subs + the wallet's account).
    fn route(&self) {
        let owner = self.wallet().pubkey;
        let mut want: HashMap<VenueId, Vec<Subscription>> = self
            .routes
            .keys()
            .map(|&v| {
                (
                    v,
                    owner
                        .map(|owner| Subscription::Account { owner })
                        .into_iter()
                        .collect(),
                )
            })
            .collect();
        let mut add = |v: VenueId, s: Subscription| {
            if let Some(l) = want.get_mut(&v)
                && !l.contains(&s)
            {
                l.push(s);
            }
        };
        let perps: Vec<VenueId> = self.perp_venues().collect();
        for s in lock(&self.subs).iter().cloned() {
            match s {
                Sub::Ticker { venue, symbol } => add(venue, Subscription::Ticker { symbol }),
                Sub::Book {
                    venue: BookVenue::Venue(v),
                    symbol,
                    ..
                } => add(v, Subscription::Book { symbol }),
                Sub::Book {
                    venue: BookVenue::Merged(_),
                    symbol,
                    venues,
                    ..
                } => {
                    for &v in perps
                        .iter()
                        .filter(|v| venues.as_ref().is_none_or(|l| l.contains(v)))
                    {
                        add(
                            v,
                            Subscription::Book {
                                symbol: symbol.clone(),
                            },
                        );
                    }
                }
                Sub::Candles {
                    venue,
                    symbol,
                    interval,
                } => add(venue, Subscription::Candles { symbol, interval }),
                Sub::Trades { venue, symbol } => add(venue, Subscription::Trades { symbol }),
            }
        }
        for (v, tx) in &self.routes {
            let new = want.remove(v).unwrap_or_default();
            tx.send_if_modified(|cur| {
                let same = cur.len() == new.len() && new.iter().all(|s| cur.contains(s));
                if !same {
                    *cur = new;
                }
                !same
            });
        }
    }

    fn venue_of(&self, market_id: &str) -> Option<(VenueId, String)> {
        let (v, sym) = market_id.split_once(':')?;
        self.venues
            .iter()
            .map(|x| x.id())
            .find(|id| id.as_str() == v)
            .map(|id| (id, sym.to_owned()))
    }

    fn merged_update(&self, sym: &str, m: &MergedBook) -> StreamEvent {
        // Venue order, so equal-price rows don't swap between updates.
        let books = self.venues.iter().filter_map(|x| m.books.get(&x.id()));
        let book = merge_books(books, m.depth, m.include.as_deref());
        StreamEvent::Book(BookUpdate {
            market_id: format!("merged:{sym}"),
            book,
        })
    }

    pub(crate) fn on_event(&self, ev: Event) {
        let mut extra = vec![];
        match &ev {
            Event::Account(a) => {
                let mut acc = lock(&self.accounts);
                if acc.set_account(a.clone()) {
                    extra.push(StreamEvent::Desk(acc.desk()));
                }
            }
            Event::Status { venue, status } => {
                let mut acc = lock(&self.accounts);
                if acc.set_status(*venue, *status) {
                    extra.push(StreamEvent::Desk(acc.desk()));
                }
                if *status == VenueStatus::Disconnected {
                    for (sym, m) in lock(&self.merged).iter_mut() {
                        if m.books.remove(venue).is_some() {
                            extra.push(self.merged_update(sym, m));
                        }
                    }
                }
            }
            Event::Book { market_id, book } => {
                if let Some((v, sym)) = self.venue_of(market_id)
                    && let Some(m) = lock(&self.merged).get_mut(&sym)
                    && m.include.as_ref().is_none_or(|l| l.contains(&v))
                {
                    m.books.insert(v, book.clone());
                    extra.push(self.merged_update(&sym, m));
                }
            }
            _ => {}
        }
        self.emit(ev.into());
        extra.into_iter().for_each(|e| self.emit(e));
    }

    // ---------- reads ----------

    pub fn venue(&self, id: VenueId) -> Result<&Arc<dyn Venue>> {
        self.venues
            .iter()
            .find(|v| v.id() == id)
            .ok_or_else(|| Error::Other(format!("venue {} not configured", id.as_str())))
    }

    fn owner(&self) -> Result<Pubkey> {
        self.wallet()
            .pubkey
            .ok_or_else(|| Error::Auth("no wallet: create, import or watch one".into()))
    }

    pub async fn markets(&self, venue: VenueId) -> Result<Vec<Market>> {
        self.venue(venue)?.markets().await
    }

    pub async fn tickers(&self, venue: VenueId) -> Result<Vec<Ticker>> {
        self.venue(venue)?.tickers().await
    }

    pub async fn events(&self) -> Result<Vec<PredictionEvent>> {
        self.venue(VenueId::JupiterPredict)?.events().await
    }

    pub async fn book(&self, venue: VenueId, symbol: &str) -> Result<Book> {
        self.venue(venue)?.book(symbol).await
    }

    pub async fn candles(
        &self,
        venue: VenueId,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        self.venue(venue)?.candles(symbol, interval, from, to).await
    }

    /// Fresh read; also feeds the desk.
    pub async fn account(&self, venue: VenueId) -> Result<VenueAccount> {
        let a = self.venue(venue)?.account(&self.owner()?).await?;
        let mut acc = lock(&self.accounts);
        if acc.set_account(a.clone()) {
            let d = acc.desk();
            drop(acc);
            self.emit(StreamEvent::Desk(d));
        }
        Ok(a)
    }

    pub async fn fills(&self, venue: VenueId) -> Result<Vec<Fill>> {
        self.venue(venue)?.fills(&self.owner()?).await
    }

    pub fn desk(&self) -> Desk {
        lock(&self.accounts).desk()
    }

    // ---------- trading ----------

    async fn signer(&self, name: &'static str) -> Result<KeySigner> {
        let w = self.wallet();
        if w.pubkey.is_none() {
            return Err(Error::Signer("no wallet".into()));
        }
        if !w.can_sign {
            return Err(Error::Signer(
                "watch-only wallet: trading is disabled".into(),
            ));
        }
        let keys = self.keys.clone();
        blocking(move || keys.signer(name)).await
    }

    /// Pacifica trades sign with the bound agent key when there is one.
    fn trade_key(&self, venue: VenueId) -> &'static str {
        if venue == VenueId::Pacifica && self.wallet().agent.is_some() {
            PACIFICA_AGENT
        } else {
            MAIN
        }
    }

    pub async fn place_order(&self, venue: VenueId, req: &OrderRequest) -> Result<OrderResult> {
        let v = self.venue(venue)?;
        let s = self.signer(self.trade_key(venue)).await?;
        v.place_order(req, &s).await
    }

    pub async fn cancel_order(
        &self,
        venue: VenueId,
        symbol: &str,
        venue_order_id: &str,
    ) -> Result<()> {
        let v = self.venue(venue)?;
        let s = self.signer(self.trade_key(venue)).await?;
        v.cancel_order(symbol, venue_order_id, &s).await
    }

    pub async fn set_position_tpsl(
        &self,
        venue: VenueId,
        symbol: &str,
        side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
    ) -> Result<()> {
        let v = self.venue(venue)?;
        let s = self.signer(self.trade_key(venue)).await?;
        v.set_position_tpsl(symbol, side, take_profit, stop_loss, &s)
            .await
    }

    pub async fn cancel_all(&self, venue: VenueId, symbol: Option<&str>) -> Result<u32> {
        let v = self.venue(venue)?;
        let s = self.signer(self.trade_key(venue)).await?;
        v.cancel_all(symbol, &s).await
    }

    pub async fn order_status(
        &self,
        venue: VenueId,
        client_id: &str,
    ) -> Result<Option<OrderResult>> {
        self.venue(venue)?
            .order_status(&self.owner()?, client_id)
            .await
    }

    // ---------- wallet ----------

    pub fn wallet_status(&self) -> WalletStatus {
        let w = self.wallet();
        WalletStatus {
            kind: match (w.pubkey, w.can_sign) {
                (None, _) => WalletKind::None,
                (Some(_), true) => WalletKind::Key,
                (Some(_), false) => WalletKind::WatchOnly,
            },
            pubkey: w.pubkey.map(|p| p.to_string()),
            pacifica_agent: w.agent.map(|p| p.to_string()),
        }
    }

    async fn keys_do(
        &self,
        f: impl FnOnce(&Keystore) -> Result<()> + Send + 'static,
    ) -> Result<WalletStatus> {
        let keys = self.keys.clone();
        let res = blocking(move || f(&keys)).await;
        let status = self.reload_wallet().await?;
        res.map(|()| status)
    }

    /// Re-read the keychain; on owner change reset the desk and re-route account streams.
    async fn reload_wallet(&self) -> Result<WalletStatus> {
        let keys = self.keys.clone();
        let w = blocking(move || read_wallet(&keys)).await?;
        let old = std::mem::replace(
            &mut *self.wallet.write().unwrap_or_else(|e| e.into_inner()),
            w,
        );
        self.setup.pacifica_main(w.agent.and(w.pubkey));
        if old.pubkey != w.pubkey {
            let d = {
                let mut acc = lock(&self.accounts);
                acc.reset(no_key_status(&w));
                acc.desk()
            };
            self.emit(StreamEvent::Desk(d));
            self.route();
        }
        Ok(self.wallet_status())
    }

    pub async fn wallet_create(&self) -> Result<WalletStatus> {
        self.keys_do(|k| k.create(MAIN).map(drop)).await
    }

    /// Base58 keypair / seed, or a 12/24-word phrase. Never logged.
    pub async fn wallet_import(&self, secret: String) -> Result<WalletStatus> {
        self.keys_do(move |k| k.import(MAIN, &secret).map(drop))
            .await
    }

    pub async fn wallet_watch(&self, pubkey: String) -> Result<WalletStatus> {
        self.keys_do(move |k| k.import_watch_only(MAIN, &pubkey).map(drop))
            .await
    }

    /// Base58 64-byte keypair. Always prompts Touch ID.
    pub async fn wallet_export(&self) -> Result<String> {
        let keys = self.keys.clone();
        blocking(move || keys.export(MAIN).map(|s| s.expose().clone())).await
    }

    /// Removes the main key (or watch-only pubkey) and the Pacifica agent key.
    pub async fn wallet_delete(&self) -> Result<WalletStatus> {
        self.keys_do(|k| {
            k.delete(PACIFICA_AGENT)?;
            k.delete(MAIN)
        })
        .await
    }

    pub fn security_get(&self) -> SecurityMode {
        self.keys.mode().into()
    }

    pub fn security_set(&self, mode: SecurityMode) -> Result<SecurityMode> {
        self.keys.set_mode(mode.into())?;
        let json = serde_json::to_vec(&mode).map_err(|e| Error::Other(e.to_string()))?;
        std::fs::write(self.data_dir.join(SECURITY_FILE), json)
            .map_err(|e| Error::Other(format!("save security mode: {e}")))?;
        Ok(mode)
    }

    // ---------- venue setup (state-changing; always Touch ID) ----------

    /// Phoenix account (~0.04 SOL rent). Returns the tx signature.
    pub async fn phoenix_register(&self) -> Result<String> {
        let s = self.signer(MAIN).await?;
        self.setup.phoenix_register(&s).await
    }

    /// Phoenix deposit/withdraw of "USDC" | "SOL". Returns the tx signature.
    pub async fn phoenix_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: Decimal,
    ) -> Result<String> {
        let s = self.signer(MAIN).await?;
        self.setup.phoenix_funds(deposit, asset, amount, &s).await
    }

    /// Create (or reuse) the `pacifica_agent` key and bind it to the main wallet.
    pub async fn pacifica_bind_agent(&self) -> Result<WalletStatus> {
        let main = self.signer(MAIN).await?;
        let keys = self.keys.clone();
        let (agent, created) = blocking(move || match keys.pubkey(PACIFICA_AGENT)? {
            Some(pk) => Ok((pk, false)),
            None => Ok((keys.create(PACIFICA_AGENT)?, true)),
        })
        .await?;
        if let Err(e) = self.setup.pacifica_bind_agent(&main, &agent).await {
            if created {
                let keys = self.keys.clone();
                if let Err(d) = blocking(move || keys.delete(PACIFICA_AGENT)).await {
                    tracing::warn!(error = %d, "unbound agent key not removed");
                }
            }
            return Err(e);
        }
        self.reload_wallet().await
    }

    /// Redeem a Pacifica beta code (venue said `beta_access_required`).
    pub async fn pacifica_claim_access(&self, code: &str) -> Result<()> {
        let s = self.signer(MAIN).await?;
        self.setup.pacifica_claim_access(&s, code).await
    }

    /// Pacifica USDC withdraw to the main wallet. Main key, always Touch ID; never retried.
    pub async fn pacifica_withdraw(&self, amount: Decimal) -> Result<()> {
        let s = self.signer(MAIN).await?;
        self.setup.pacifica_withdraw(&s, amount).await
    }

    /// Claim a resolved winning prediction position. `None` = nothing to claim.
    pub async fn jupiter_claim(&self, position_pubkey: &str) -> Result<Option<String>> {
        let s = self.signer(MAIN).await?;
        self.setup.jupiter_claim(position_pubkey, &s).await
    }
}

/// Runs a venue's stream until it ends cleanly; restarts with backoff when it errors.
pub(crate) async fn run_venue(
    v: Arc<dyn Venue>,
    subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) {
    let venue = v.id();
    let mut backoff = BACKOFF_MIN;
    loop {
        let started = Instant::now();
        match v.run(subs.clone(), tx.clone()).await {
            Ok(()) => return,
            Err(e) => {
                tracing::warn!(venue = venue.as_str(), error = %e, retry_in = ?backoff, "venue stream failed");
                if tx
                    .send(Event::Status {
                        venue,
                        status: VenueStatus::Disconnected,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
        if started.elapsed() >= BACKOFF_RESET {
            backoff = BACKOFF_MIN;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(BACKOFF_MAX);
    }
}
