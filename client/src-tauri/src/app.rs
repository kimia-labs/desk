//! App core: venues, wallet, unified desk, stream routing. Tauri-free so it is tested with fakes.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_engine::algo::{AlgoSpec, AlgoState, Exec, MarketRules, Runner};
use desk_engine::pair::{self, LegExec, PairExec, PairLegSpec, PairSpec, PairState, PairStatus};
use desk_engine::{Accounts, merge_books, run_venue};
use desk_model::{
    Book, Candle, Decimal, Desk, Error, Event, Fill, FundingRate, Market, OrderRequest,
    OrderResult, OrderSide, PredictionEvent, PredictionQuote, Pubkey, Result, Side, Signer, Size,
    Subscription, Ticker, TpSl, Venue, VenueAccount, VenueId, VenueStatus,
};
use desk_signer::{FileVault, KeySigner, Keystore, MAIN, PACIFICA_AGENT, TouchIdMode};
use desk_wire::{BATCH_EVERY, Batch};
use tokio::sync::{Notify, mpsc, watch};
use zeroize::Zeroizing;

use crate::dto::{
    BookUpdate, BookVenue, EquityPoint, SecurityMode, SessionStatus, StreamEvent, Sub,
    WalletBalances, WalletCreated, WalletKind, WalletStatus, WalletStorage,
};
use crate::equity::EquityLog;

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
    /// On-chain USDC deposit (min 10) into the main wallet's Pacifica account; tx signature.
    async fn pacifica_deposit(&self, main: &dyn Signer, amount: Decimal) -> Result<String>;
    /// Main account Pacifica orders go out for when signed by the agent key. None = sign as main.
    fn pacifica_main(&self, main: Option<Pubkey>);
    async fn jupiter_claim(&self, position: &str, main: &dyn Signer) -> Result<Option<String>>;
    /// The wallet's own (SOL, USDC), outside any venue. Read-only RPC.
    async fn wallet_balances(&self, owner: &Pubkey) -> Result<(f64, f64)>;
    /// Jupiter Predict order preview (live Polymarket book + fees). Read-only.
    async fn jupiter_quote(
        &self,
        symbol: &str,
        side: OrderSide,
        outcome: Side,
        size: &Size,
    ) -> Result<PredictionQuote>;
}

/// Where wallet keys live. New wallets go in `file` (encrypted, password or Touch ID).
/// `legacy` is a wallet made before that, still in the Keychain until the user moves it.
pub struct KeyStores {
    pub file: Arc<FileVault>,
    pub file_keys: Keystore,
    pub legacy: Option<Keystore>,
}

/// A user-typed password: wiped from memory when dropped.
pub type Password = Zeroizing<String>;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Wallet {
    /// Main key or watch-only pubkey: the owner for account reads.
    pubkey: Option<Pubkey>,
    can_sign: bool,
    agent: Option<Pubkey>,
    /// Disconnected but still stored in the Keychain: `wallet_create` reconnects it.
    saved: Option<Pubkey>,
    /// The saved wallet holds a key (false = watch-only).
    saved_can_sign: bool,
}

struct MergedBook {
    depth: usize,
    include: Option<Vec<VenueId>>,
    books: HashMap<VenueId, Book>,
}

pub const DEFAULT_DEPTH: usize = 50;
const SECURITY_FILE: &str = "security.json";
/// Running and paused algos; restored as paused on launch.
const ALGOS_FILE: &str = "algos.json";
/// Every funding-arb pair, so the desk regroups legs after a restart.
const PAIRS_FILE: &str = "pairs.json";
const PAIR_FUNDING_EVERY: Duration = Duration::from_secs(60);
const WALLET_DISCONNECTED_FILE: &str = "wallet-disconnected";
const WALLET_REREAD_AFTER: Duration = Duration::from_secs(300);
/// Tauri evals Channel JSON under 8 KiB directly; bigger goes via a fetch that can be lost.
pub const BATCH_MAX_BYTES: usize = 7 * 1024;

/// A sink that queues events and a pump that sends them as JSON-array chunks every
/// `BATCH_EVERY`. The pump ends once the sink is dropped (a new stream replaced it).
pub fn batched_sink(
    send: impl Fn(String) + Send + Sync + 'static,
) -> (Sink, impl Future<Output = ()> + Send + 'static) {
    let batch = Arc::new(Mutex::new(Batch::default()));
    let weak = Arc::downgrade(&batch);
    let pump = async move {
        let mut tick = tokio::time::interval(BATCH_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(batch) = weak.upgrade() else { return };
            let chunks = lock(&batch).drain_json(BATCH_MAX_BYTES);
            chunks.into_iter().for_each(&send);
        }
    };
    let sink: Sink = Box::new(move |ev| lock(&batch).push(ev));
    (sink, pump)
}

pub struct App {
    venues: Vec<Arc<dyn Venue>>,
    setup: Box<dyn Setup>,
    file: Arc<FileVault>,
    file_keys: Keystore,
    /// Set while the wallet is still in the Keychain (`wallet_migrate` clears it).
    legacy: Mutex<Option<Keystore>>,
    data_dir: PathBuf,
    wallet: RwLock<Wallet>,
    /// When a Keychain wallet read last failed (see `wallet_status_fresh`).
    wallet_read_failed: Mutex<Option<Instant>>,
    accounts: Mutex<Accounts>,
    equity: EquityLog,
    sink: RwLock<Option<Sink>>,
    subs: Mutex<Vec<Sub>>,
    routes: HashMap<VenueId, watch::Sender<Vec<Subscription>>>,
    /// Signals a venue's run loop to reconnect now (UI Retry).
    restarts: HashMap<VenueId, Arc<Notify>>,
    /// Per merged symbol: latest book per venue.
    merged: Mutex<HashMap<String, MergedBook>>,
    algos: Runner,
    /// Algo state changes; taken by `start`.
    algo_changes: Mutex<Option<mpsc::UnboundedReceiver<AlgoState>>>,
    pairs: Mutex<HashMap<String, PairState>>,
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

fn read_wallet(keys: &Keystore, dir: &Path) -> Result<Wallet> {
    let pubkey = cached_pubkey(keys, dir, MAIN)?;
    let can_sign = pubkey.is_some() && keys.can_sign(MAIN)?;
    if disconnected(dir) {
        return Ok(Wallet {
            saved: pubkey,
            saved_can_sign: can_sign,
            ..Wallet::default()
        });
    }
    let agent = if can_sign {
        cached_pubkey(keys, dir, PACIFICA_AGENT)?
    } else {
        None
    };
    Ok(Wallet {
        pubkey,
        can_sign,
        agent,
        saved: None,
        saved_can_sign: false,
    })
}

/// Marker: the user disconnected the wallet. The key stays in the Keychain.
fn disconnected_marker(dir: &Path) -> PathBuf {
    dir.join(WALLET_DISCONNECTED_FILE)
}

fn disconnected(dir: &Path) -> bool {
    disconnected_marker(dir).exists()
}

fn set_disconnected(dir: &Path, on: bool) -> Result<()> {
    let path = disconnected_marker(dir);
    let res = if on {
        std::fs::write(&path, b"")
    } else {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    };
    res.map_err(|e| Error::Other(format!("wallet connection state: {e}")))
}

fn pubkey_cache(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("pubkey-{name}.txt"))
}

/// A stored key's public key. The Keychain is only asked whether the item exists (never
/// prompts); the key itself comes from a cache file, so reading it doesn't make macOS ask for
/// the login password on every launch of a rebuilt app. Public data, safe in a plain file.
fn cached_pubkey(keys: &Keystore, dir: &Path, name: &str) -> Result<Option<Pubkey>> {
    if !keys.has_pubkey(name)? {
        return Ok(None);
    }
    let path = pubkey_cache(dir, name);
    if let Ok(s) = std::fs::read_to_string(&path)
        && let Ok(pk) = Pubkey::from_base58(s.trim())
    {
        return Ok(Some(pk));
    }
    let pk = keys.pubkey(name)?;
    if let Some(pk) = pk
        && let Err(e) = std::fs::write(&path, pk.to_string())
    {
        tracing::warn!(error = %e, name, "pubkey cache not written");
    }
    Ok(pk)
}

/// Drop cached public keys after a key is created, imported or deleted.
fn forget_pubkeys(dir: &Path) {
    for name in [MAIN, PACIFICA_AGENT] {
        let _ = std::fs::remove_file(pubkey_cache(dir, name));
    }
}

/// First wallet sets the file's password; later ones must give the same password.
fn ready_file(file: &FileVault, password: &str, touch_id: bool) -> Result<()> {
    if file.is_set_up() {
        file.verify(password)
    } else {
        file.init(password, touch_id)
    }
}

fn load_algos(dir: &Path) -> Vec<AlgoState> {
    let Ok(raw) = std::fs::read(dir.join(ALGOS_FILE)) else {
        return vec![];
    };
    serde_json::from_slice(&raw).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "algos.json unreadable; saved algos dropped");
        vec![]
    })
}

/// Saved pairs. One caught mid-open or mid-close by a crash comes back `Unhedged`: its orders'
/// fate is unknown, so the user checks positions.
fn load_pairs(dir: &Path) -> HashMap<String, PairState> {
    let Ok(raw) = std::fs::read(dir.join(PAIRS_FILE)) else {
        return HashMap::new();
    };
    let saved: Vec<PairState> = serde_json::from_slice(&raw).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "pairs.json unreadable; saved pairs dropped");
        vec![]
    });
    saved
        .into_iter()
        .map(|mut p| {
            if matches!(p.status, PairStatus::Opening | PairStatus::Closing) {
                p.status = PairStatus::Unhedged;
                p.message = Some("app closed mid-order: check both positions, then close".into());
            }
            (p.id.clone(), p)
        })
        .collect()
}

pub(crate) fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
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
        stores: KeyStores,
        data_dir: PathBuf,
    ) -> Arc<Self> {
        let KeyStores {
            file,
            file_keys,
            legacy,
        } = stores;
        let keys = legacy.clone().unwrap_or_else(|| file_keys.clone());
        if let Ok(raw) = std::fs::read(data_dir.join(SECURITY_FILE)) {
            match serde_json::from_slice::<TouchIdMode>(&raw) {
                Ok(m) => {
                    for ks in legacy.iter().chain([&file_keys]) {
                        if let Err(e) = ks.set_mode(m) {
                            tracing::warn!(error = %e, "saved security mode rejected");
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "security.json unreadable"),
            }
        }
        let (wallet, wallet_read_failed) = match read_wallet(&keys, &data_dir) {
            Ok(w) => (w, None),
            Err(e) => {
                tracing::warn!(error = %e, "wallet read failed");
                (Wallet::default(), Some(Instant::now()))
            }
        };
        setup.pacifica_main(wallet.agent.and(wallet.pubkey));
        let ids: Vec<VenueId> = venues.iter().map(|v| v.id()).collect();
        let (algos, algo_changes) = Runner::new();
        algos.restore(load_algos(&data_dir));
        let equity = EquityLog::new(&data_dir);
        equity.compact(unix_ms());
        let app = Arc::new(Self {
            equity,
            algos,
            algo_changes: Mutex::new(Some(algo_changes)),
            pairs: Mutex::new(load_pairs(&data_dir)),
            accounts: Mutex::new(Accounts::new(&ids, no_key_status(&wallet))),
            routes: ids.iter().map(|&v| (v, watch::channel(vec![]).0)).collect(),
            restarts: ids.iter().map(|&v| (v, Arc::default())).collect(),
            venues,
            setup,
            file,
            file_keys,
            legacy: Mutex::new(legacy),
            data_dir,
            wallet: RwLock::new(wallet),
            wallet_read_failed: Mutex::new(wallet_read_failed),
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
                self.restarts[&v.id()].clone(),
            ));
        }
        let app = self.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                app.on_event(ev);
            }
        });
        if let Some(mut changes) = lock(&self.algo_changes).take() {
            let app = self.clone();
            tokio::spawn(async move {
                while let Some(s) = changes.recv().await {
                    app.on_algo(s);
                }
            });
        }
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(PAIR_FUNDING_EVERY);
            loop {
                tick.tick().await;
                app.accrue_pair_funding().await;
            }
        });
    }

    /// Persist, follow the books running algos need, and tell the UI.
    fn on_algo(&self, s: AlgoState) {
        self.save_algos();
        self.route();
        self.emit(StreamEvent::Algo(s));
    }

    // ponytail: rewrites the whole file per change (a chase re-quote at most ~1/s); fine for a
    // handful of algos.
    fn save_algos(&self) {
        let live: Vec<AlgoState> = self
            .algos
            .list()
            .into_iter()
            .filter(|a| a.status.is_live())
            .collect();
        let res = serde_json::to_vec(&live)
            .map_err(|e| e.to_string())
            .and_then(|j| {
                std::fs::write(self.data_dir.join(ALGOS_FILE), j).map_err(|e| e.to_string())
            });
        if let Err(e) = res {
            tracing::warn!(error = %e, "algos not saved");
        }
    }

    /// The store the wallet lives in now.
    fn keys(&self) -> Keystore {
        lock(&self.legacy)
            .clone()
            .unwrap_or_else(|| self.file_keys.clone())
    }

    /// Both stores: settings and lock apply to whichever holds the wallet.
    fn all_keys(&self) -> Vec<Keystore> {
        lock(&self.legacy)
            .iter()
            .cloned()
            .chain([self.file_keys.clone()])
            .collect()
    }

    /// Wipe unlocked keys (sleep, screen lock, quit, the UI's Lock button).
    pub fn lock(&self) {
        self.all_keys().iter().for_each(Keystore::lock);
    }

    /// Touch ID (`password` None) or the password loads every trade key. No-op if unlocked,
    /// every-trade mode or watch-only.
    pub async fn session_unlock(&self, password: Option<Password>) -> Result<()> {
        let keys = self.keys();
        blocking(move || keys.unlock(password.as_deref().map(String::as_str))).await
    }

    /// Single-use approval for the next deposit / withdraw / venue setup (60 s).
    pub async fn session_confirm(&self, password: Option<Password>) -> Result<()> {
        let keys = self.keys();
        blocking(move || keys.confirm(password.as_deref().map(String::as_str))).await
    }

    pub fn session_status(&self) -> SessionStatus {
        self.keys().status().into()
    }

    /// UI input: restarts the idle auto-lock timer. Never prompts.
    pub fn session_activity(&self) {
        self.keys().touch();
    }

    /// `f` runs whenever trade keys leave memory (idle, sleep, lock, mode change).
    pub fn on_session_locked(&self, f: impl Fn() + Send + Sync + 'static) {
        let f = Arc::new(f);
        for ks in self.all_keys() {
            let f = f.clone();
            ks.on_lock(move || f());
        }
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

    /// Drop the venue's connection and reconnect now, skipping any backoff wait.
    pub fn venue_restart(&self, venue: VenueId) -> Result<()> {
        self.restarts
            .get(&venue)
            .ok_or_else(|| Error::Other(format!("venue {} not configured", venue.as_str())))?
            .notify_one();
        Ok(())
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
        self.venues.iter().map(|v| v.id()).filter(|v| v.is_perp())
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
                Sub::PoolStats { .. } | Sub::Launches => {}
            }
        }
        for (venue, symbol) in self.algos.active_markets() {
            add(venue, Subscription::Book { symbol });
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
                self.algos.feeds().account(a);
                if let Some(owner) = self.wallet().pubkey {
                    self.equity.record(&owner, a, unix_ms());
                }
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
                    self.algos.feeds().clear_venue(*venue);
                    for (sym, m) in lock(&self.merged).iter_mut() {
                        if m.books.remove(venue).is_some() {
                            extra.push(self.merged_update(sym, m));
                        }
                    }
                }
            }
            Event::Book { market_id, book } => {
                if let Some((v, sym)) = self.venue_of(market_id) {
                    self.algos.feeds().book(v, &sym, book);
                    if let Some(m) = lock(&self.merged).get_mut(&sym)
                        && m.include.as_ref().is_none_or(|l| l.contains(&v))
                    {
                        m.books.insert(v, book.clone());
                        extra.push(self.merged_update(&sym, m));
                    }
                }
            }
            _ => {}
        }
        self.emit(ev.into());
        extra.into_iter().for_each(|e| self.emit(e));
    }

    // ---------- reads ----------

    pub fn venue(&self, id: VenueId) -> Result<&Arc<dyn Venue>> {
        if id == VenueId::Solana {
            return Err(Error::Rejected {
                code: "unsupported".into(),
                message: "solana is a data venue served by desk-server".into(),
            });
        }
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

    pub async fn funding_history(
        &self,
        venue: VenueId,
        symbol: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<FundingRate>> {
        self.venue(venue)?.funding_history(symbol, from, to).await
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

    /// Portfolio chart: the connected wallet's equity over `[from, to]` (unix ms), only for
    /// time the app was open. Empty with no wallet.
    pub fn equity_history(&self, from: i64, to: i64) -> Vec<EquityPoint> {
        self.wallet()
            .pubkey
            .map(|o| self.equity.history(&o, from, to))
            .unwrap_or_default()
    }

    // ---------- trading ----------

    pub(crate) async fn signer(&self, name: &'static str) -> Result<KeySigner> {
        let w = self.wallet();
        if w.pubkey.is_none() {
            return Err(Error::Signer("no wallet".into()));
        }
        if !w.can_sign {
            return Err(Error::Signer(
                "watch-only wallet: trading is disabled".into(),
            ));
        }
        let keys = self.keys();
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

    /// Several orders for one click (scale): one signer, one result per request in order.
    pub async fn place_orders(
        &self,
        venue: VenueId,
        reqs: &[OrderRequest],
    ) -> Result<Vec<Result<OrderResult>>> {
        let v = self.venue(venue)?;
        let s = self.signer(self.trade_key(venue)).await?;
        Ok(v.place_orders(reqs, &s).await)
    }

    // ---------- algos ----------

    /// Market rules plus a signer owned by the algo's task, dropped when it ends or pauses.
    /// The signer follows the Touch ID mode like any trade (see `Keystore`): it unlocks nothing
    /// beyond what one manual order would.
    async fn market(&self, venue: VenueId, symbol: &str) -> Result<Market> {
        self.venue(venue)?
            .markets()
            .await?
            .into_iter()
            .find(|m| m.symbol == symbol)
            .ok_or_else(|| Error::Other(format!("{} has no market {symbol}", venue.as_str())))
    }

    async fn algo_exec(&self, venue: VenueId, symbol: &str) -> Result<Exec> {
        let v = self.venue(venue)?.clone();
        let rules = MarketRules::from_market(&self.market(venue, symbol).await?)?;
        let owner = self.owner()?;
        let signer: Arc<dyn Signer> = Arc::new(self.signer(self.trade_key(venue)).await?);
        Ok(Exec {
            venue: v,
            signer,
            owner,
            rules,
        })
    }

    pub async fn algo_start(&self, spec: AlgoSpec) -> Result<AlgoState> {
        let exec = self.algo_exec(spec.venue, &spec.symbol).await?;
        self.algos.start(spec, exec)
    }

    pub async fn algo_resume(&self, id: &str) -> Result<AlgoState> {
        let spec = self
            .algos
            .get(id)
            .ok_or_else(|| Error::Other(format!("no algo {id}")))?
            .spec;
        let exec = self.algo_exec(spec.venue, &spec.symbol).await?;
        self.algos.resume(id, exec)
    }

    pub fn algo_pause(&self, id: &str) -> Result<()> {
        self.algos.pause(id)
    }

    pub fn algo_cancel(&self, id: &str) -> Result<()> {
        self.algos.cancel(id)
    }

    pub fn algo_list(&self) -> Vec<AlgoState> {
        self.algos.list()
    }

    /// Pair legs trade spot through Jupiter; `venue` keeps refusing Solana for everything else.
    fn pair_venue(&self, id: VenueId) -> Result<Arc<dyn Venue>> {
        if id == VenueId::Solana {
            return Ok(Arc::new(crate::spot::JupSpotVenue::default()));
        }
        self.venue(id).cloned()
    }

    async fn leg_exec(&self, leg: &PairLegSpec) -> Result<LegExec> {
        let market = if leg.venue == VenueId::Solana {
            crate::server_venue::ServerSpot::current()?
                .token(&leg.symbol)
                .await?
        } else {
            self.market(leg.venue, &leg.symbol).await?
        };
        Ok(LegExec {
            venue: self.pair_venue(leg.venue)?,
            signer: Arc::new(self.signer(self.trade_key(leg.venue)).await?),
            market,
        })
    }

    /// Both venues' markets and signers (one unlock covers both in session mode).
    async fn pair_exec(&self, long: &PairLegSpec, short: &PairLegSpec) -> Result<PairExec> {
        Ok(PairExec {
            long: self.leg_exec(long).await?,
            short: self.leg_exec(short).await?,
            owner: self.owner()?,
        })
    }

    fn on_pair(&self, p: &PairState) {
        let all: Vec<PairState> = {
            let mut pairs = lock(&self.pairs);
            pairs.insert(p.id.clone(), p.clone());
            pairs.values().cloned().collect()
        };
        // ponytail: rewrites the file per change (a few per open/close, one per hour each).
        let res = serde_json::to_vec(&all)
            .map_err(|e| e.to_string())
            .and_then(|j| {
                std::fs::write(self.data_dir.join(PAIRS_FILE), j).map_err(|e| e.to_string())
            });
        if let Err(e) = res {
            tracing::warn!(error = %e, "pairs not saved");
        }
        self.emit(StreamEvent::Pair(p.clone()));
    }

    /// Checks both venues, then sends both legs at once. Returns the settled pair (also
    /// streamed as `pair` events while it runs).
    pub async fn pair_open(&self, spec: PairSpec) -> Result<PairState> {
        let x = self.pair_exec(&spec.long, &spec.short).await?;
        let size = pair::prepare(&spec, &x).await?;
        Ok(pair::open(pair::new_id(), &spec, size, &x, &|p| self.on_pair(p)).await)
    }

    /// Close both legs reduce-only. Open or Unhedged pairs only; one close at a time.
    pub async fn pair_close(&self, id: &str) -> Result<PairState> {
        let p = lock(&self.pairs)
            .get(id)
            .cloned()
            .ok_or_else(|| Error::Other(format!("no pair {id}")))?;
        if !p.status.is_held() {
            return Err(Error::Rejected {
                code: "pair".into(),
                message: format!("pair is {:?}, nothing to close", p.status),
            });
        }
        let x = self
            .pair_exec(
                &PairLegSpec {
                    venue: p.long.venue,
                    symbol: p.long.symbol.clone(),
                },
                &PairLegSpec {
                    venue: p.short.venue,
                    symbol: p.short.symbol.clone(),
                },
            )
            .await?;
        // Claim it under the lock so a second click can't close it twice.
        {
            let mut pairs = lock(&self.pairs);
            match pairs.get_mut(id) {
                Some(cur) if cur.status == p.status => cur.status = PairStatus::Closing,
                _ => {
                    return Err(Error::Rejected {
                        code: "pair".into(),
                        message: "pair changed meanwhile; try again".into(),
                    });
                }
            }
        }
        Ok(pair::close(p, &x, &|p| self.on_pair(p)).await)
    }

    /// Newest first.
    pub fn pairs(&self) -> Vec<PairState> {
        let mut v: Vec<PairState> = lock(&self.pairs).values().cloned().collect();
        v.sort_by(|a, b| b.opened_at.cmp(&a.opened_at).then(a.id.cmp(&b.id)));
        v
    }

    /// Funding for held pairs, once per hour boundary (cheap no-op otherwise).
    pub(crate) async fn accrue_pair_funding(&self) {
        let Some(owner) = self.wallet().pubkey else {
            return;
        };
        let now = unix_ms();
        let held: Vec<PairState> = lock(&self.pairs)
            .values()
            .filter(|p| p.status.is_held() && p.funding_hour + 3_600_000 <= now)
            .cloned()
            .collect();
        for mut p in held {
            let (Ok(long), Ok(short)) = (
                self.pair_venue(p.long.venue),
                self.pair_venue(p.short.venue),
            ) else {
                continue;
            };
            if pair::accrue_funding(&mut p, long.as_ref(), short.as_ref(), &owner, now).await {
                // A close may have started meanwhile: only write back over a held pair.
                let still_held = lock(&self.pairs)
                    .get(&p.id)
                    .is_some_and(|cur| cur.status == p.status);
                if !still_held {
                    continue;
                }
                self.on_pair(&p);
                if p.auto_close
                    && p.status == PairStatus::Open
                    && pair::spread_flipped(&p, long.as_ref(), short.as_ref()).await
                {
                    match self.pair_close(&p.id).await {
                        Ok(c) => tracing::info!(id = %c.id, status = ?c.status, "pair auto-closed"),
                        // Retried next hour (e.g. signer locked).
                        Err(e) => tracing::warn!(error = %e, "pair auto-close failed"),
                    }
                }
            }
        }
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
            saved: w.saved.map(|p| p.to_string()),
            saved_kind: w.saved.map(|_| {
                if w.saved_can_sign {
                    WalletKind::Key
                } else {
                    WalletKind::WatchOnly
                }
            }),
            storage: if lock(&self.legacy).is_some() {
                WalletStorage::Keychain
            } else {
                WalletStorage::File
            },
            password_set: self.file.is_set_up(),
            touch_id: self.file.touch_id(),
        }
    }

    /// Any key change connects whatever is stored afterwards.
    async fn keys_do(
        &self,
        f: impl FnOnce(&Keystore) -> Result<()> + Send + 'static,
    ) -> Result<WalletStatus> {
        set_disconnected(&self.data_dir, false)?;
        let keys = self.keys();
        let res = blocking(move || f(&keys)).await;
        forget_pubkeys(&self.data_dir);
        let status = self.reload_wallet().await?;
        res.map(|()| status)
    }

    /// Re-read the keychain; on owner change reset the desk and re-route account streams.
    async fn reload_wallet(&self) -> Result<WalletStatus> {
        let keys = self.keys();
        let dir = self.data_dir.clone();
        let w = blocking(move || read_wallet(&keys, &dir)).await?;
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

    /// Status for the UI. With no wallet cached, re-reads the Keychain first: a failed read at
    /// startup must not hide a stored wallet for the whole session.
    /// A failed read may have been a declined macOS password prompt: don't re-prompt on every
    /// UI retry, only after `WALLET_REREAD_AFTER`.
    pub async fn wallet_status_fresh(&self) -> Result<WalletStatus> {
        if self.wallet().pubkey.is_some() {
            return Ok(self.wallet_status());
        }
        if lock(&self.wallet_read_failed).is_some_and(|t| t.elapsed() < WALLET_REREAD_AFTER) {
            return Err(Error::Signer(
                "Keychain read failed recently; retrying later".into(),
            ));
        }
        let r = self.reload_wallet().await;
        *lock(&self.wallet_read_failed) = r.as_ref().err().map(|_| Instant::now());
        r
    }

    /// Stop using the wallet (accounts, trading) but keep its key in the Keychain.
    /// `wallet_create` reconnects it.
    pub async fn wallet_disconnect(&self) -> Result<WalletStatus> {
        set_disconnected(&self.data_dir, true)?;
        self.reload_wallet().await
    }

    /// Reconnects a stored wallet if there is one (no phrase). Otherwise makes a new one from a
    /// 12-word phrase, shown once, in the encrypted file (setting `password` on first use).
    pub async fn wallet_create(&self, password: Password, touch_id: bool) -> Result<WalletCreated> {
        if disconnected(&self.data_dir) {
            set_disconnected(&self.data_dir, false)?;
            self.reload_wallet().await?;
        }
        let status = self.wallet_status_fresh().await?;
        if status.kind != WalletKind::None {
            return Ok(WalletCreated {
                status,
                phrase: None,
            });
        }
        let phrase = Arc::new(Mutex::new(None));
        let out = phrase.clone();
        let file = self.file.clone();
        let status = self
            .keys_do(move |k| {
                ready_file(&file, &password, touch_id)?;
                let (_, words) = k.create_with_phrase(MAIN)?;
                *lock(&out) = Some(words.expose().clone());
                Ok(())
            })
            .await?;
        let phrase = lock(&phrase).take();
        Ok(WalletCreated { status, phrase })
    }

    /// Base58 keypair / seed, or a 12/24-word phrase, into the encrypted file. Never logged.
    pub async fn wallet_import(
        &self,
        secret: Password,
        password: Password,
        touch_id: bool,
    ) -> Result<WalletStatus> {
        let file = self.file.clone();
        self.keys_do(move |k| {
            ready_file(&file, &password, touch_id)?;
            k.import(MAIN, &secret).map(drop)
        })
        .await
    }

    /// Watch-only: no password needed.
    pub async fn wallet_watch(&self, pubkey: String) -> Result<WalletStatus> {
        self.keys_do(move |k| k.import_watch_only(MAIN, &pubkey).map(drop))
            .await
    }

    /// Base58 64-byte keypair. Always asks: Touch ID (`password` None) or the password.
    pub async fn wallet_export(&self, password: Option<Password>) -> Result<String> {
        let keys = self.keys();
        blocking(move || {
            keys.export(MAIN, password.as_deref().map(String::as_str))
                .map(|s| s.expose().clone())
        })
        .await
    }

    /// Removes the main key (or watch-only pubkey) and the Pacifica agent key. A signing
    /// wallet asks first (Touch ID or password). The encrypted file goes too, so the next
    /// wallet sets a new password.
    pub async fn wallet_delete(&self, password: Option<Password>) -> Result<WalletStatus> {
        let on_file = lock(&self.legacy).is_none();
        let file = self.file.clone();
        self.keys_do(move |k| {
            if k.can_sign(MAIN)? {
                k.confirm(password.as_deref().map(String::as_str))?;
            }
            k.delete(PACIFICA_AGENT)?;
            k.delete(MAIN)?;
            if on_file {
                file.destroy()?;
            }
            Ok(())
        })
        .await
    }

    pub async fn wallet_change_password(&self, old: Password, new: Password) -> Result<()> {
        let file = self.file.clone();
        blocking(move || file.change_password(&old, &new)).await
    }

    /// Touch ID on needs the password once; off drops the Keychain copy of the file key.
    pub async fn wallet_set_touch_id(
        &self,
        enabled: bool,
        password: Password,
    ) -> Result<WalletStatus> {
        let file = self.file.clone();
        blocking(move || file.set_touch_id(enabled, &password)).await?;
        Ok(self.wallet_status())
    }

    /// Moves a Keychain wallet into the encrypted file: one Touch ID, checked before the
    /// Keychain copy is deleted.
    pub async fn wallet_migrate(&self, password: Password, touch_id: bool) -> Result<WalletStatus> {
        let legacy = lock(&self.legacy)
            .clone()
            .ok_or_else(|| Error::Signer("wallet is already in the encrypted file".into()))?;
        let (file, dest) = (self.file.clone(), self.file_keys.clone());
        blocking(move || {
            ready_file(&file, &password, touch_id)?;
            legacy.migrate_into(&dest, &password)
        })
        .await?;
        *lock(&self.legacy) = None;
        forget_pubkeys(&self.data_dir);
        self.reload_wallet().await
    }

    /// SOL and USDC held by the wallet itself (works watch-only). Errors with no wallet.
    pub async fn wallet_balances(&self) -> Result<WalletBalances> {
        let owner = self.owner()?;
        let (sol, usdc) = self.setup.wallet_balances(&owner).await?;
        Ok(WalletBalances { sol, usdc })
    }

    pub fn security_get(&self) -> SecurityMode {
        self.keys().mode().into()
    }

    pub fn security_set(&self, mode: SecurityMode) -> Result<SecurityMode> {
        for ks in self.all_keys() {
            ks.set_mode(mode.into())?;
        }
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
        let keys = self.keys();
        let (agent, created) = blocking(move || match keys.pubkey(PACIFICA_AGENT)? {
            Some(pk) => Ok((pk, false)),
            None => Ok((keys.create(PACIFICA_AGENT)?, true)),
        })
        .await?;
        if let Err(e) = self.setup.pacifica_bind_agent(&main, &agent).await {
            if created {
                let keys = self.keys();
                if let Err(d) = blocking(move || keys.delete(PACIFICA_AGENT)).await {
                    tracing::warn!(error = %d, "unbound agent key not removed");
                }
            }
            return Err(e);
        }
        if created {
            forget_pubkeys(&self.data_dir);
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

    /// Pacifica USDC deposit from the main wallet. Main key, always Touch ID; sent once, an
    /// unconfirmed tx is `Unknown` and never retried.
    pub async fn pacifica_deposit(&self, amount: Decimal) -> Result<String> {
        let s = self.signer(MAIN).await?;
        self.setup.pacifica_deposit(&s, amount).await
    }

    /// Claim a resolved winning prediction position. `None` = nothing to claim.
    pub async fn jupiter_claim(&self, position_pubkey: &str) -> Result<Option<String>> {
        let s = self.signer(MAIN).await?;
        self.setup.jupiter_claim(position_pubkey, &s).await
    }

    /// Needs no wallet: a preview from public data.
    pub async fn prediction_quote(
        &self,
        symbol: &str,
        side: OrderSide,
        outcome: Side,
        size: &Size,
    ) -> Result<PredictionQuote> {
        self.setup.jupiter_quote(symbol, side, outcome, size).await
    }
}
