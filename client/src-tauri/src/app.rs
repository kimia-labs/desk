//! App core: venues, wallet, unified desk, stream routing. Tauri-free so it is tested with fakes.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_engine::algo::{AlgoSpec, AlgoState, AlgoStatus, Exec, MarketRules, Runner, venue_name};
use desk_engine::pair::{self, LegExec, PairExec, PairLegSpec, PairSpec, PairState, PairStatus};
use desk_engine::{Accounts, merge_books, run_venue};
use desk_hyperliquid::Approval;
use desk_model::{
    Book, Candle, Decimal, Desk, Error, Event, Fill, FundingRate, Market, OpenOrder, OrderKind,
    OrderRequest, OrderResult, OrderSide, OrderTerms, PredictionEvent, PredictionQuote, Pubkey,
    Result, Side, Signer, Size, Subscription, Ticker, TimeInForce, TpSl, Venue, VenueAccount,
    VenueId, VenueStatus, VenueTwap,
};
use desk_signer::{
    FileVault, HYPERLIQUID_AGENT, HYPERLIQUID_PENDING, KeySigner, Keystore, MAIN, PACIFICA_AGENT,
    TouchIdMode,
};
use desk_wire::{BATCH_EVERY, Batch};
use tokio::sync::{Notify, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, mpsc, watch};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::dead_man::DeadMan;
use crate::dto::{
    BookUpdate, BookVenue, EquityPoint, HyperliquidCheck, LossLimit, SecurityMode, SentOrder,
    SessionStatus, StreamEvent, Sub, VenueFlows, WalletBalances, WalletCreated, WalletInfo,
    WalletKind, WalletStatus, WalletStorage,
};
use crate::equity::EquityLog;
use crate::files;
use crate::guard::{LossGuard, day_pnl, day_start, opens, sells_spot};
use crate::history::History;
use crate::order_log::{
    Logged, OrderAction, OrderFrom, OrderLog, OrderLogEntry, Started, describe_stops, sent_from,
};
use crate::timing::TimedSigner;
use crate::transfers::{MoveKind, Moves};
use crate::wallets::{self, Wallets, check_wallet_name};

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
    fn phoenix_fee(&self, level: crate::dto::PhoenixFee);
    async fn pacifica_bind_agent(&self, main: &dyn Signer, agent: &Pubkey) -> Result<()>;
    async fn pacifica_claim_access(&self, main: &dyn Signer, code: &str) -> Result<()>;
    async fn pacifica_withdraw(&self, main: &dyn Signer, amount: Decimal) -> Result<()>;
    /// On-chain USDC deposit (min 10) into the main wallet's Pacifica account; tx signature.
    async fn pacifica_deposit(&self, main: &dyn Signer, amount: Decimal) -> Result<String>;
    /// Main account Pacifica orders go out for when signed by the agent key. None = sign as main.
    fn pacifica_main(&self, main: Option<Pubkey>);
    /// Who approved a Hyperliquid API wallet (its 0x address). Read-only.
    async fn hyperliquid_approval(&self, agent: &str) -> Result<Approval>;
    /// Account Hyperliquid balances and orders belong to. None = not linked.
    fn hyperliquid_user(&self, account: Option<String>);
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

#[derive(Debug, Clone, Default, PartialEq)]
struct Wallet {
    /// Main key or watch-only pubkey: the owner for account reads.
    pubkey: Option<Pubkey>,
    can_sign: bool,
    agent: Option<Pubkey>,
    /// Hyperliquid account (0x) whose API wallet key is stored here.
    hyperliquid: Option<String>,
    /// Address of an API wallet made here, not approved yet.
    hyperliquid_pending: Option<String>,
    /// Disconnected but still stored in the Keychain: `wallet_create` reconnects it.
    saved: Option<Pubkey>,
    /// The saved wallet holds a key (false = watch-only).
    saved_can_sign: bool,
    /// Every wallet on this Mac.
    all: Vec<WalletInfo>,
}

impl Wallet {
    /// The wallet the UI shows: the one in use, or the disconnected one it offers to reconnect.
    fn shown(&self) -> Option<Pubkey> {
        self.pubkey.or(self.saved)
    }
}

/// The wallet in use: its keys and the folder with its venue links, algos and pairs.
struct Active {
    id: String,
    keys: Keystore,
    dir: PathBuf,
}

struct MergedBook {
    depth: usize,
    include: Option<Vec<VenueId>>,
    books: HashMap<VenueId, Book>,
}

/// A venue silent for this long has old prices: its levels leave the merged book.
const BOOK_MAX_AGE: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 10_000 });

pub const DEFAULT_DEPTH: usize = 50;
const SECURITY_FILE: &str = "security.json";
/// Running and paused algos; restored as paused on launch.
const ALGOS_FILE: &str = "algos.json";
/// Every funding-arb pair, so the desk regroups legs after a restart.
const PAIRS_FILE: &str = "pairs.json";
const PAIR_FUNDING_EVERY: Duration = Duration::from_secs(60);
/// Under the 10 minutes after which the Portfolio chart calls it a gap (portfolioMath.ts).
const EQUITY_LOG_EVERY: Duration = Duration::from_secs(4 * 60);
/// Fills whose stop-loss the venue hasn't started: how soon Desk sets one.
const GUARD_EVERY: Duration = Duration::from_secs(1);
/// Two reads per perp venue each time, only while a loss limit is set.
const LOSS_CHECK_EVERY: Duration = Duration::from_secs(20);
/// How long quitting, a wallet switch or a panic waits for algos and pairs to finish.
const PAUSE_WAIT: Duration = Duration::from_secs(8);
/// How long a lock waits for algos to pull their opening orders.
const LOCK_WAIT: Duration = Duration::from_secs(5);
/// The idle lock comes this much earlier while algos have orders to pull.
const PULL_AHEAD_MS: i64 = 8_000;
/// Funding is paid once an hour at most.
const FUNDING_FRESH: Duration = Duration::from_secs(300);
/// The linked Hyperliquid account's address. Public data; the key is in the wallet file.
const HYPERLIQUID_FILE: &str = "hyperliquid-account.txt";
/// Addresses of the linked and of the waiting API wallet, so checking them opens no key.
const HYPERLIQUID_AGENT_FILE: &str = "hyperliquid-agent.txt";
const HYPERLIQUID_PENDING_FILE: &str = "hyperliquid-pending.txt";
const WALLET_DISCONNECTED_FILE: &str = "wallet-disconnected";
const WALLET_REREAD_AFTER: Duration = Duration::from_secs(300);
/// How long a wallet change waits for the last signer to finish, and for account reads.
const SIGNER_WAIT: Duration = Duration::from_secs(2);
const READS_WAIT: Duration = Duration::from_secs(20);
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
    pub(crate) setup: Box<dyn Setup>,
    wallets: Wallets,
    active: RwLock<Active>,
    /// Shared by everything that signs or is about to; taken whole to change the wallet. So no
    /// signer of one wallet is alive while another is in use.
    signing: Arc<tokio::sync::RwLock<()>>,
    /// Shared by account reads, so none spans two wallets.
    reads: tokio::sync::RwLock<()>,
    /// Venue streams and their event pump, once started. A wallet change replaces them all, so an
    /// account snapshot of the last wallet still on its way is never taken for the new one's.
    streams: Mutex<Vec<JoinHandle<()>>>,
    me: Weak<App>,
    data_dir: PathBuf,
    wallet: RwLock<Wallet>,
    /// When a Keychain wallet read last failed (see `wallet_status_fresh`).
    wallet_read_failed: Mutex<Option<Instant>>,
    accounts: Mutex<Accounts>,
    equity: EquityLog,
    pub(crate) history: History,
    pub(crate) order_log: Arc<OrderLog>,
    pub(crate) moves: Moves,
    pub(crate) guard: LossGuard,
    pub(crate) exits: crate::exits::Exits,
    /// By window label.
    pub(crate) sinks: RwLock<HashMap<String, Sink>>,
    pub(crate) window_subs: Mutex<HashMap<String, Vec<Sub>>>,
    /// Every window's together.
    subs: Mutex<Vec<Sub>>,
    routes: HashMap<VenueId, watch::Sender<Vec<Subscription>>>,
    /// Signals a venue's run loop to reconnect now (UI Retry).
    restarts: HashMap<VenueId, Arc<Notify>>,
    /// Per merged symbol: latest book per venue.
    merged: Mutex<HashMap<String, MergedBook>>,
    /// Last market data from each venue.
    heard: Mutex<HashMap<VenueId, Instant>>,
    /// By venue order id: what Desk's own resting limits were sent with.
    terms: Mutex<HashMap<(VenueId, String), OrderTerms>>,
    /// One Hyperliquid setup step at a time: the ticket and Settings both poll.
    hyperliquid_setup: tokio::sync::Mutex<()>,
    algos: Runner,
    /// Algo state changes; taken by `start`.
    algo_changes: Mutex<Option<mpsc::UnboundedReceiver<AlgoState>>>,
    pairs: Mutex<HashMap<String, PairState>>,
    pub(crate) awake: crate::awake::Awake,
    pub(crate) spot_orders: crate::spot_limits::SpotOrders,
    pub(crate) copier: crate::copy::Copier,
    pub(crate) dead_man: DeadMan,
    notices: Mutex<Notices>,
    /// One lock at a time: sleep, screen lock and the button may come together.
    locking: tokio::sync::Mutex<()>,
    /// Counts UI input, to call off an idle lock under way.
    activity: AtomicU64,
    funding: Mutex<FundingToday>,
}

/// Funding received today per wallet and venue, and when it was read.
type FundingToday = HashMap<(Pubkey, VenueId, i64), (Instant, f64)>;

type NoticeHook = Box<dyn Fn(&str) + Send>;

/// Things the user must know that no command returned.
#[derive(Default)]
struct Notices {
    /// Not shown in the window yet.
    unseen: Vec<String>,
    /// Sends one as a notification right away.
    hook: Option<NoticeHook>,
}

/// "buy 1 SOL at 100 on Pacifica", for each order an algo has on the book.
fn order_names(a: &AlgoState) -> impl Iterator<Item = String> {
    let venue = venue_name(a.spec.venue);
    (a.order_lines().into_iter()).map(move |l| format!("{l} on {venue}"))
}

/// The whole order, so an approval can't be spent on a different size, side or market.
fn approval_id(venue: VenueId, req: &OrderRequest) -> Result<String> {
    serde_json::to_string(&(venue, req)).map_err(|e| Error::Other(format!("order: {e}")))
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keychain calls block (and `export` shows Touch ID): keep them off the async workers.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Other(format!("task: {e}")))?
}

/// `root`: the app's data folder; `dir`: this wallet's own.
fn read_wallet(keys: &Keystore, root: &Path, dir: &Path) -> Result<Wallet> {
    std::fs::create_dir_all(dir).map_err(|e| Error::Other(format!("wallet folder: {e}")))?;
    let pubkey = cached_pubkey(keys, dir, MAIN)?;
    let can_sign = pubkey.is_some() && keys.can_sign(MAIN)?;
    if disconnected(root) {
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
    let hyperliquid = if can_sign && keys.can_sign(HYPERLIQUID_AGENT)? {
        std::fs::read_to_string(dir.join(HYPERLIQUID_FILE)).ok()
    } else {
        None
    };
    let hyperliquid_pending = if can_sign && keys.can_sign(HYPERLIQUID_PENDING)? {
        std::fs::read_to_string(dir.join(HYPERLIQUID_PENDING_FILE)).ok()
    } else {
        None
    };
    Ok(Wallet {
        pubkey,
        can_sign,
        agent,
        hyperliquid,
        hyperliquid_pending,
        saved: None,
        saved_can_sign: false,
        all: vec![],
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
pub(crate) fn cached_pubkey(keys: &Keystore, dir: &Path, name: &str) -> Result<Option<Pubkey>> {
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

fn save_text(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text)
        .map_err(|e| Error::Other(format!("{} not saved: {e}", path.display())))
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

/// A wallet's venue links and saved work. Gone with the wallet: the next one in its place must
/// not inherit them.
fn forget_wallet_files(dir: &Path) -> Result<()> {
    for name in [
        ALGOS_FILE,
        PAIRS_FILE,
        HYPERLIQUID_FILE,
        HYPERLIQUID_AGENT_FILE,
        HYPERLIQUID_PENDING_FILE,
        crate::spot_limits::FILE,
        crate::copy::FILE,
    ] {
        files::remove(&dir.join(name))
            .map_err(|e| Error::Other(format!("{name} not removed: {e}")))?;
    }
    forget_pubkeys(dir);
    Ok(())
}

fn refuse(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

/// Saved algos, and what the user must know about them.
fn load_algos(dir: &Path) -> (Vec<AlgoState>, Vec<String>) {
    let saved = files::load::<Vec<AlgoState>>(&dir.join(ALGOS_FILE), "algos");
    let algos = saved.value.unwrap_or_default();
    let orders: Vec<String> = algos.iter().flat_map(order_names).collect();
    let left = (!orders.is_empty()).then(|| {
        format!(
            "Algos left these orders on the venue when Desk closed: {}. Check them",
            orders.join(", ")
        )
    });
    (algos, saved.problem.into_iter().chain(left).collect())
}

/// Saved pairs. One caught mid-open or mid-close by a crash comes back `Unhedged`: its orders'
/// fate is unknown, so the user checks positions.
fn load_pairs(dir: &Path) -> (HashMap<String, PairState>, Option<String>) {
    let saved = files::load::<Vec<PairState>>(&dir.join(PAIRS_FILE), "pairs");
    let pairs = (saved.value.unwrap_or_default().into_iter())
        .map(|mut p| {
            if matches!(p.status, PairStatus::Opening | PairStatus::Closing) {
                p.status = PairStatus::Unhedged;
                p.message = Some("app closed mid-order: check both positions, then close".into());
            }
            (p.id.clone(), p)
        })
        .collect();
    (pairs, saved.problem)
}

pub(crate) fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Orders these algos have on a venue, and algos still waiting for one.
fn algos_left(algos: &[AlgoState]) -> Vec<String> {
    let busy = (algos.iter())
        .filter(|a| a.status == AlgoStatus::Running && a.order_lines().is_empty())
        .map(|a| {
            let venue = venue_name(a.spec.venue);
            format!("an algo on {} ({venue}) is still busy", a.spec.symbol)
        });
    algos.iter().flat_map(order_names).chain(busy).collect()
}

pub(crate) fn order_name(o: &OpenOrder, venue: &str) -> String {
    let side = match o.side {
        OrderSide::Buy => "buy",
        OrderSide::Sell => "sell",
    };
    let at = (o.trigger_price.or(o.price)).map_or(String::new(), |p| format!(" at {p}"));
    format!("{side} {} {}{at} on {venue}", o.size, o.symbol)
}

fn no_key_status(w: &Wallet) -> VenueStatus {
    if w.pubkey.is_some() {
        VenueStatus::Disconnected
    } else {
        VenueStatus::NeedsKey
    }
}

/// None = unknown. A venue with no account for this wallet has moved nothing.
pub(crate) fn known<T>(read: Result<Vec<T>>) -> Option<Vec<T>> {
    match read {
        Ok(rows) => Some(rows),
        Err(Error::NotOnboarded) => Some(vec![]),
        Err(e) => {
            tracing::debug!(error = %e, "account history not read");
            None
        }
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
        let wallets = Wallets::new(stores, &data_dir);
        if let Ok(raw) = std::fs::read(data_dir.join(SECURITY_FILE)) {
            match serde_json::from_slice::<TouchIdMode>(&raw) {
                Ok(m) => {
                    for ks in wallets.first_keys() {
                        if let Err(e) = ks.set_mode(m) {
                            tracing::warn!(error = %e, "saved security mode rejected");
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "security.json unreadable"),
            }
        }
        let id = wallets.last_active();
        let active = Active {
            keys: wallets.keystore(&id),
            dir: wallets.dir(&id),
            id,
        };
        let (wallet, wallet_read_failed) = match read_wallet(&active.keys, &data_dir, &active.dir) {
            Ok(w) => (
                Wallet {
                    all: wallets.list(&active.id),
                    ..w
                },
                None,
            ),
            Err(e) => {
                tracing::warn!(error = %e, "wallet read failed");
                (Wallet::default(), Some(Instant::now()))
            }
        };
        setup.pacifica_main(wallet.agent.and(wallet.pubkey));
        setup.hyperliquid_user(wallet.hyperliquid.clone());
        let ids: Vec<VenueId> = venues.iter().map(|v| v.id()).collect();
        let (algos, algo_changes) = Runner::new();
        let (saved, mut notices) = load_algos(&active.dir);
        algos.restore(saved);
        let (pairs, problem) = load_pairs(&active.dir);
        notices.extend(problem);
        let (guard, problem) = LossGuard::new(&data_dir);
        notices.extend(problem);
        let (dead_man, problem) = DeadMan::new(&data_dir);
        notices.extend(problem);
        let equity = EquityLog::new(&data_dir);
        let history = History::new(&data_dir);
        let order_log = OrderLog::new(&data_dir);
        let moves = Moves::new(&data_dir);
        equity.compact(unix_ms());
        let app = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            guard,
            exits: Default::default(),
            equity,
            history,
            order_log,
            moves,
            algos,
            algo_changes: Mutex::new(Some(algo_changes)),
            pairs: Mutex::new(pairs),
            awake: Default::default(),
            spot_orders: Default::default(),
            copier: Default::default(),
            dead_man,
            notices: Mutex::new(Notices {
                unseen: notices,
                hook: None,
            }),
            locking: tokio::sync::Mutex::default(),
            activity: AtomicU64::new(0),
            funding: Mutex::default(),
            accounts: Mutex::new(Accounts::new(&ids, no_key_status(&wallet))),
            routes: ids.iter().map(|&v| (v, watch::channel(vec![]).0)).collect(),
            restarts: ids.iter().map(|&v| (v, Arc::default())).collect(),
            venues,
            setup,
            wallets,
            active: RwLock::new(active),
            signing: Arc::default(),
            reads: tokio::sync::RwLock::default(),
            streams: Mutex::default(),
            data_dir,
            wallet: RwLock::new(wallet),
            wallet_read_failed: Mutex::new(wallet_read_failed),
            sinks: RwLock::default(),
            window_subs: Mutex::default(),
            subs: Mutex::new(vec![]),
            merged: Mutex::new(HashMap::new()),
            heard: Mutex::default(),
            terms: Mutex::default(),
            hyperliquid_setup: tokio::sync::Mutex::default(),
        });
        app.route();
        app
    }

    /// Spawn each venue's `run` (restarted with backoff on error) and the event pump.
    fn start_streams(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::channel(1024);
        let mut streams = lock(&self.streams);
        for v in &self.venues {
            streams.push(tokio::spawn(run_venue(
                v.clone(),
                self.routes[&v.id()].subscribe(),
                tx.clone(),
                self.restarts[&v.id()].clone(),
            )));
        }
        let app = self.clone();
        streams.push(tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                app.on_event(ev);
            }
        }));
    }

    /// Ends them and waits until none runs. True if there were any.
    async fn stop_streams(&self) -> bool {
        let streams = std::mem::take(&mut *lock(&self.streams));
        let any = !streams.is_empty();
        streams.iter().for_each(JoinHandle::abort);
        for s in streams {
            let _ = s.await;
        }
        any
    }

    pub fn start(self: &Arc<Self>) {
        self.start_streams();
        tokio::spawn(crate::own_rpc::watch(self.clone()));
        tokio::spawn(crate::spot_limits::run(self.clone()));
        tokio::spawn(crate::copy::run(self.clone()));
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
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(EQUITY_LOG_EVERY);
            loop {
                tick.tick().await;
                app.log_equity();
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(LOSS_CHECK_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.check_loss().await;
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.lock_before_idle().await;
            }
        });
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(GUARD_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.guard_fills().await;
            }
        });
        self.start_dead_man();
    }

    /// Every venue that talks to Solana uses `url` from its next request on.
    pub(crate) fn rpc_changed(&self, url: &str) {
        self.venues.iter().for_each(|v| v.set_rpc(url));
    }

    // ---------- notices ----------

    /// Shown in the window until dismissed, and sent as a notification.
    pub(crate) fn notice(&self, text: String) {
        let mut n = lock(&self.notices);
        if let Some(hook) = &n.hook {
            hook(&text);
        }
        n.unseen.push(text);
    }

    /// `hook` also gets the notices that came before it.
    pub fn on_notice(&self, hook: impl Fn(&str) + Send + 'static) {
        let mut n = lock(&self.notices);
        n.unseen.iter().for_each(|text| hook(text));
        n.hook = Some(Box::new(hook));
    }

    /// For the window: each notice once.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.notices).unseen)
    }

    /// Sets a stop on part-filled orders without asking, so only inside an unlocked session.
    pub(crate) async fn guard_fills(&self) {
        for v in self.venues.iter().filter(|v| v.has_unguarded_fills()) {
            // the wallet is changing or can't trade there
            let Ok(key) = self.trade_key(v.id()) else {
                continue;
            };
            let Ok(signer) = self.signer(key).await else {
                continue;
            };
            let may_sign = self.keys().mode() != TouchIdMode::EveryTrade && !signer.is_locked();
            let signer = may_sign.then_some(&signer as &dyn Signer);
            let line = signer.is_some().then(|| {
                let what = "stop for a filled order".to_owned();
                let (id, name) = (v.id(), self.wallet_name());
                (self.order_log).draft(name, id, OrderAction::SetStops, None, what)
            });
            let told = v.guard_fills(signer).await;
            if let Some(line) = line {
                line.guarded(!v.has_unguarded_fills(), &told);
            }
            for told in told {
                self.notice(told);
            }
        }
    }

    /// Fills in what an order's replacement must keep, where the venue doesn't show it.
    fn add_terms(&self, a: &mut VenueAccount) {
        let sent = lock(&self.terms);
        for o in a.open_orders.iter_mut().filter(|o| o.terms.is_none()) {
            o.terms = sent.get(&(a.venue, o.venue_order_id.clone())).cloned();
        }
    }

    /// Remembers what a resting limit or stop was sent with.
    /// shortcut: this run of the app only; store it once orders should stay movable over a restart.
    pub(crate) fn note_terms(&self, venue: VenueId, req: &OrderRequest, placed: &OrderResult) {
        let post_only = match req.kind {
            OrderKind::Limit { tif, .. } => tif == TimeInForce::PostOnly,
            OrderKind::Stop { .. } => false,
            OrderKind::Market { .. } => return,
        };
        if let Some(id) = &placed.venue_order_id {
            let terms = OrderTerms {
                post_only,
                take_profit: req.take_profit.clone(),
                stop_loss: req.stop_loss.clone(),
            };
            lock(&self.terms).insert((venue, id.clone()), terms);
        }
    }

    // ---------- daily loss limit ----------

    pub fn loss_limit(&self) -> LossLimit {
        self.guard.status(unix_ms())
    }

    pub async fn set_loss_limit(&self, limit_usd: Option<f64>, flatten: bool) -> Result<LossLimit> {
        self.guard.set(limit_usd, flatten, unix_ms())?;
        self.check_loss().await;
        Ok(self.loss_limit())
    }

    /// Reads today's PnL and locks opening trades at the limit. No-op without a limit.
    pub(crate) async fn check_loss(&self) {
        let _read = self.reads.read().await;
        let now = unix_ms();
        let Some(owner) = self.wallet().pubkey else {
            return;
        };
        if !self.guard.is_watching(now) {
            return;
        }
        let mut readings = vec![];
        let mut partial = vec![];
        for id in self.perp_venues().collect::<Vec<_>>() {
            let pnl = match self.venue_day_pnl(id, &owner, day_start(now)).await {
                Ok((p, is_whole)) => {
                    if !is_whole {
                        partial.push(id);
                    }
                    Some(p)
                }
                Err(Error::NotOnboarded) => Some(0.0),
                Err(e) => {
                    tracing::warn!(error = %e, venue = id.as_str(), "today's PnL not read");
                    None
                }
            };
            readings.push((id, pnl));
        }
        let is_hit = self.guard.record(&owner, readings, now);
        self.guard.note_partial(partial);
        if !is_hit {
            return;
        }
        tracing::warn!("daily loss limit reached: opening trades locked");
        for a in self.algos.list() {
            if a.status == AlgoStatus::Running && !a.spec.reduce_only {
                let _ = self.algos.pause(&a.id);
            }
        }
        let mut said =
            "Daily loss limit reached: only closing trades go through until 00:00 UTC".to_owned();
        if self.guard.has_closing() {
            // `exits::run` cancels and closes, whatever the window does
            said += ". Desk closes everything now";
            return self.notice(said);
        }
        let resting = sent_from(Some(OrderFrom::LossLimit), self.pull_orders(&owner)).await;
        if !resting.is_empty() {
            said += &format!(". Still on the venue: {}", resting.join(", "));
        }
        self.notice(said);
    }

    /// Cancels every perp venue's resting orders that could open a position, when that needs
    /// no prompt. Orders that only close stay. Returns what still rests, read fresh.
    async fn pull_orders(&self, owner: &Pubkey) -> Vec<String> {
        let can_sign = self.session_status().unlocked;
        let opening = async |id| -> Result<(Vec<OpenOrder>, Vec<VenueTwap>)> {
            match self.venue(id)?.account(owner).await {
                Ok(mut a) => {
                    (a.open_orders).retain(|o| !o.reduce_only && !sells_spot(&o.symbol, o.side));
                    (a.twaps).retain(|t| !t.reduce_only && !sells_spot(&t.symbol, t.side));
                    Ok((a.open_orders, a.twaps))
                }
                Err(Error::NotOnboarded) => Ok(Default::default()),
                Err(e) => Err(e),
            }
        };
        let mut left = vec![];
        for id in self.perp_venues().collect::<Vec<_>>() {
            let name = venue_name(id);
            if can_sign {
                // unreadable: better to lose a target than to leave an entry resting
                let done = match opening(id).await {
                    Ok((orders, twaps)) => {
                        // TWAPs first: they place new orders
                        let stopped = self.cancel_twaps(id, &twaps).await;
                        stopped.and(self.cancel_each(id, &orders).await)
                    }
                    Err(_) => self.cancel_all(id, None).await.map(drop),
                };
                if let Err(e) = done {
                    tracing::warn!(error = %e, venue = name, "resting orders not cancelled");
                }
            }
            match opening(id).await {
                Ok((orders, twaps)) => {
                    left.extend(orders.iter().map(|o| order_name(o, name)));
                    left.extend(
                        twaps
                            .iter()
                            .map(|t| format!("a {} TWAP on {name}", t.symbol)),
                    );
                }
                Err(_) => left.push(format!("{name} could not be read, check its orders")),
            }
        }
        left
    }

    /// Tries every order; the first refusal is returned at the end.
    async fn cancel_each(&self, id: VenueId, orders: &[OpenOrder]) -> Result<()> {
        let mut result = Ok(());
        for o in orders {
            let r = self.cancel_order(id, &o.symbol, &o.venue_order_id).await;
            result = result.and(r);
        }
        result
    }

    /// Fills before the account: a close landing in between is then missed until the next
    /// round, never counted twice.
    /// Second: whether every fill of the day was there to count.
    async fn venue_day_pnl(&self, id: VenueId, owner: &Pubkey, day: i64) -> Result<(f64, bool)> {
        let v = self.venue(id)?;
        let name = self.account_name(id, owner).ok_or(Error::NotOnboarded)?;
        let read = self.history.read_fills(v.as_ref(), owner, &name, day);
        let read = read.await?;
        let acct = v.account(owner).await?;
        self.equity.record(owner, &acct, unix_ms());
        let (at, start) = (self.equity.u_pnl_at(owner, id, day)).unwrap_or((unix_ms(), acct.u_pnl));
        self.guard.note_start(owner, id, at);
        let funding = self.funding_today(v.as_ref(), owner, day).await;
        let pnl = day_pnl(&read.fills, day, acct.u_pnl, start) + funding;
        Ok((pnl, read.complete_from <= day))
    }

    /// Funding received since `day` (negative: paid). 0 where the venue doesn't list it
    /// (Phoenix); the last value when a read fails.
    async fn funding_today(&self, v: &dyn Venue, owner: &Pubkey, day: i64) -> f64 {
        let key = (*owner, v.id(), day);
        let last = lock(&self.funding).get(&key).copied();
        if let Some((at, sum)) = last
            && at.elapsed() < FUNDING_FRESH
        {
            return sum;
        }
        let sum = match v.funding_payments(owner, day).await {
            Ok(rows) => (rows.iter().filter(|r| r.at >= day))
                .map(|r| r.payout_usd)
                .sum(),
            Err(e) => {
                tracing::debug!(error = %e, venue = v.id().as_str(), "today's funding not read");
                last.map_or(0.0, |l| l.1)
            }
        };
        lock(&self.funding).insert(key, (Instant::now(), sum));
        sum
    }

    /// Refuses trades that add risk once today's loss limit is reached.
    pub(crate) fn check_open(&self) -> Result<()> {
        self.guard.check_open(unix_ms())
    }

    // ---------- quitting ----------

    pub fn running_algos(&self) -> usize {
        (self.algos.list().iter())
            .filter(|a| a.status == AlgoStatus::Running)
            .count()
    }

    /// Pairs with orders on their way.
    pub fn busy_pairs(&self) -> Vec<PairState> {
        let is_busy =
            |p: &&PairState| matches!(p.status, PairStatus::Opening | PairStatus::Closing);
        lock(&self.pairs)
            .values()
            .filter(is_busy)
            .cloned()
            .collect()
    }

    /// What quitting now would leave behind: orders on a venue, and trades under way.
    pub fn left_behind(&self) -> Vec<String> {
        let mut left = algos_left(&self.algos.list());
        left.extend(self.busy_pairs().iter().map(|p| {
            let doing = match p.status {
                PairStatus::Opening => "opening",
                _ => "closing",
            };
            format!("the {} pair is still {doing}", p.short.symbol)
        }));
        left
    }

    /// Panic: ends every algo but trailing stops, which keep protecting. Returns what is still
    /// on its way or on a venue.
    pub async fn algo_stop_all(&self) -> Vec<String> {
        algos_left(&self.algos.stop_all(PAUSE_WAIT).await)
    }

    /// Pauses every running algo (pulling its resting orders) and waits for that and for pairs
    /// under way, up to `PAUSE_WAIT`. They come back paused on the next launch.
    pub async fn pause_algos(&self) {
        for a in self.algos.list() {
            if a.status == AlgoStatus::Running {
                let _ = self.algos.pause(&a.id);
            }
        }
        let give_up = tokio::time::Instant::now() + PAUSE_WAIT;
        while self.running_algos() + self.busy_pairs().len() > 0
            && tokio::time::Instant::now() < give_up
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.save_algos();
    }

    /// Persist, follow the books running algos need, keep the Mac awake for them, tell the UI.
    fn on_algo(&self, s: AlgoState) {
        self.awake.set(self.running_algos() > 0);
        self.save_algos();
        self.route();
        self.emit(StreamEvent::Algo(s));
    }

    // ponytail: rewrites the whole file per change (a chase re-quote at most ~1/s); fine for a
    // handful of algos.
    fn save_algos(&self) {
        // held until written, so one wallet's algos can't land in another's folder
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        self.save_algos_to(&active.dir);
    }

    fn save_algos_to(&self, dir: &Path) {
        let live: Vec<AlgoState> = self
            .algos
            .list()
            .into_iter()
            .filter(AlgoState::is_saved)
            .collect();
        if let Err(e) = files::save(&dir.join(ALGOS_FILE), &live) {
            tracing::warn!(error = %e, "algos not saved");
        }
    }

    /// The keys of the wallet in use.
    pub(crate) fn keys(&self) -> Keystore {
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        active.keys.clone()
    }

    pub(crate) fn wallet_dir(&self) -> PathBuf {
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        active.dir.clone()
    }

    fn active_id(&self) -> String {
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        active.id.clone()
    }

    /// Settings and lock apply to every store that may hold unlocked keys.
    fn all_keys(&self) -> Vec<Keystore> {
        let mut all = self.wallets.first_keys();
        all.push(self.keys());
        all
    }

    /// Wipe unlocked keys (sleep, screen lock, quit, the UI's Lock button).
    pub fn lock(&self) {
        self.all_keys().iter().for_each(Keystore::lock);
    }

    /// `lock`, but algos pull their opening orders first, while they can still sign.
    pub async fn lock_safely(&self) {
        self.pull_and_lock(None).await;
    }

    /// `idle_since`: the activity count this idle lock is based on; input since then calls it off.
    async fn pull_and_lock(&self, idle_since: Option<u64>) {
        let _one = self.locking.lock().await;
        if !self.session_status().unlocked {
            return self.lock();
        }
        let (left, ()) = tokio::join!(self.algos.before_lock(LOCK_WAIT), self.rest_dead_man());
        if idle_since.is_some_and(|n| n != self.activity.load(Ordering::Relaxed)) {
            return self.algos.lock_done();
        }
        self.lock();
        self.algos.lock_done();
        let left = algos_left(&left);
        if !left.is_empty() {
            self.notice(format!(
                "Desk is locked. These orders stay on the venue: {}",
                left.join(", ")
            ));
        }
    }

    /// The idle lock wipes the keys without a word: go ahead of it while algos have orders out.
    async fn lock_before_idle(&self) {
        let has_orders = |a: &AlgoState| {
            a.status == AlgoStatus::Running && !a.spec.reduce_only && !a.order_lines().is_empty()
        };
        let seen = self.activity.load(Ordering::Relaxed);
        let is_due = (self.session_status().lock_at).is_some_and(|t| t - unix_ms() < PULL_AHEAD_MS);
        let has_work = || self.algos.list().iter().any(has_orders) || self.is_dead_man_set();
        if is_due && has_work() {
            self.pull_and_lock(Some(seen)).await;
        }
    }

    /// Touch ID (`password` None) or the password loads every trade key. No-op if unlocked,
    /// every-trade mode or watch-only.
    pub async fn session_unlock(&self, password: Option<Password>) -> Result<()> {
        let _held = self.hold()?;
        let keys = self.keys();
        blocking(move || keys.unlock(password.as_deref().map(String::as_str))).await
    }

    /// Single-use approval for the next deposit / withdraw / venue setup (60 s).
    pub async fn session_confirm(&self, password: Option<Password>) -> Result<()> {
        let _held = self.hold()?;
        let keys = self.keys();
        blocking(move || keys.confirm(password.as_deref().map(String::as_str))).await
    }

    /// One approval for exactly these orders, each sent once (60 s). Every-trade mode only.
    pub async fn session_confirm_orders(
        &self,
        password: Option<Password>,
        orders: &[(VenueId, OrderRequest)],
    ) -> Result<()> {
        let ids = (orders.iter())
            .map(|(venue, req)| approval_id(*venue, req))
            .collect::<Result<_>>()?;
        let keys = self.keys();
        blocking(move || keys.confirm_orders(password.as_deref().map(String::as_str), ids)).await
    }

    pub fn session_status(&self) -> SessionStatus {
        self.keys().status().into()
    }

    /// UI input: restarts the idle auto-lock timer. Never prompts.
    pub fn session_activity(&self) {
        self.activity.fetch_add(1, Ordering::Relaxed);
        self.keys().touch();
    }

    /// `f` runs whenever trade keys leave memory (idle, sleep, lock, mode change).
    pub fn on_session_locked(&self, f: impl Fn() + Send + Sync + 'static) {
        let f = Arc::new(f);
        self.wallets.on_locked(f.clone());
        for ks in self.all_keys() {
            let f = f.clone();
            ks.on_lock(move || f());
        }
    }

    /// The account a venue's record belongs to. None: nothing is linked there.
    pub(crate) fn account_name(&self, venue: VenueId, owner: &Pubkey) -> Option<String> {
        match venue {
            VenueId::Hyperliquid => self.wallet().hyperliquid,
            _ => Some(owner.to_string()),
        }
    }

    fn wallet(&self) -> Wallet {
        self.wallet
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn emit(&self, ev: StreamEvent) {
        for sink in self
            .sinks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
        {
            sink(ev.clone());
        }
    }

    // ---------- streams ----------

    /// Drop the venue's connection and reconnect now, skipping any backoff wait.
    pub fn venue_restart(&self, venue: VenueId) -> Result<()> {
        self.restarts
            .get(&venue)
            .ok_or_else(|| Error::Other(format!("venue {} not configured", venue.as_str())))?
            .notify_one();
        Ok(())
    }

    /// Full desired subscription set.
    pub(crate) fn subscribe(&self, subs: Vec<Sub>) {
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

    pub(crate) fn venue_ids(&self) -> Vec<VenueId> {
        self.venues.iter().map(|v| v.id()).collect()
    }

    pub(crate) fn perp_venues(&self) -> impl Iterator<Item = VenueId> + '_ {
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
        let heard = lock(&self.heard).clone();
        let is_live = |v: &VenueId| heard.get(v).is_some_and(|t| t.elapsed() < BOOK_MAX_AGE);
        let ids = self.venues.iter().map(|x| x.id());
        let books = ids.filter(is_live).filter_map(|v| m.books.get(&v));
        let book = merge_books(books, m.depth, m.include.as_deref());
        StreamEvent::Book(BookUpdate {
            market_id: format!("merged:{sym}"),
            book,
        })
    }

    pub(crate) fn on_event(&self, mut ev: Event) {
        if let Event::Account(a) = &mut ev {
            self.add_terms(a);
        }
        let mut extra = vec![];
        // any market counts: a quiet book on a live venue is still right
        let market_id = match &ev {
            Event::Ticker(t) => Some(&t.market_id),
            Event::Book { market_id, .. } | Event::Trades { market_id, .. } => Some(market_id),
            _ => None,
        };
        if let Some((venue, _)) = market_id.and_then(|id| self.venue_of(id)) {
            lock(&self.heard).insert(venue, Instant::now());
        }
        match &ev {
            Event::Account(a) => {
                self.algos.feeds().account(a);
                self.algos.forget_gone(a);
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

    pub(crate) fn owner(&self) -> Result<Pubkey> {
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
        let _read = self.reads.read().await;
        let mut a = self.venue(venue)?.account(&self.owner()?).await?;
        self.add_terms(&mut a);
        let mut acc = lock(&self.accounts);
        if acc.set_account(a.clone()) {
            let d = acc.desk();
            drop(acc);
            self.emit(StreamEvent::Desk(d));
        }
        Ok(a)
    }

    pub async fn fills(&self, venue: VenueId) -> Result<Vec<Fill>> {
        let _read = self.reads.read().await;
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

    pub(crate) fn data_dir(&self) -> &std::path::Path {
        &self.data_dir
    }

    /// Deposits, withdrawals and funding since `since` (unix ms), per venue.
    pub async fn flows(&self, since: i64) -> Result<Vec<VenueFlows>> {
        let _read = self.reads.read().await;
        let owner = self.owner()?;
        let mut out = vec![];
        for v in &self.venues {
            let (transfers, funding) = tokio::join!(
                v.transfers(&owner, since),
                v.funding_payments(&owner, since)
            );
            out.push(VenueFlows {
                venue: v.id(),
                transfers: known(transfers),
                funding: known(funding),
            });
        }
        Ok(out)
    }

    /// Logs every connected venue's account again: a quiet account sends nothing, and without
    /// rows that looks the same as Desk being closed.
    fn log_equity(&self) {
        let Some(owner) = self.wallet().pubkey else {
            return;
        };
        for a in &self.desk().venues {
            if a.status == VenueStatus::Ok && (a.collateral_usd.is_some() || a.equity_usd != 0.0) {
                self.equity.record(&owner, a, unix_ms());
            }
        }
    }

    // ---------- trading ----------

    /// Taken by everything that signs, before it looks at the wallet: until it is dropped the
    /// wallet can't change.
    pub(crate) fn hold(&self) -> Result<OwnedRwLockReadGuard<()>> {
        self.signing.clone().try_read_owned().map_err(|_| {
            refuse(
                "wallet_busy",
                "Desk is changing wallets or updating. Nothing was sent; try again",
            )
        })
    }

    /// `hold` for a request from the UI, which names the wallet it had on screen.
    pub(crate) fn hold_shown(&self, shown: Option<&str>) -> Result<OwnedRwLockReadGuard<()>> {
        let held = self.hold()?;
        self.check_shown(shown)?;
        Ok(held)
    }

    fn check_shown(&self, shown: Option<&str>) -> Result<()> {
        if self.wallet().shown().map(|p| p.to_string()).as_deref() == shown {
            return Ok(());
        }
        Err(refuse(
            "wallet_changed",
            "The wallet changed. Nothing was sent; check which one is shown and try again",
        ))
    }

    /// Nothing signs and no algo runs while the guard lives.
    pub(crate) async fn exclusive(&self) -> Result<OwnedRwLockWriteGuard<()>> {
        let give_up = tokio::time::Instant::now() + SIGNER_WAIT;
        loop {
            match self.running_algos() {
                0 => {}
                n => {
                    return Err(refuse(
                        "algos_running",
                        format!(
                            "{n} running algo(s) trade with this wallet. Pause or cancel them first"
                        ),
                    ));
                }
            }
            // a paused algo drops its signer a moment after it says so
            if let Ok(all) = self.signing.clone().try_write_owned() {
                return Ok(all);
            }
            if tokio::time::Instant::now() >= give_up {
                return Err(refuse(
                    "wallet_busy",
                    "An order or approval is still in progress. Try again when it is done",
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Refuses while the wallet is changing, and keeps it from changing as long as the signer
    /// lives (an algo keeps one while it runs).
    pub(crate) async fn signer(&self, name: &'static str) -> Result<KeySigner> {
        let held = self.hold()?;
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
        let signer = blocking(move || keys.signer(name)).await?;
        if name == MAIN && Some(signer.pubkey()) != w.pubkey {
            return Err(Error::Signer("stored key isn't the wallet shown".into()));
        }
        Ok(signer.holding(held))
    }

    /// Pacifica trades sign with the bound agent key when there is one; Hyperliquid ones always
    /// with the linked API wallet.
    pub(crate) fn trade_key(&self, venue: VenueId) -> Result<&'static str> {
        let w = self.wallet();
        match venue {
            VenueId::Pacifica if w.agent.is_some() => Ok(PACIFICA_AGENT),
            VenueId::Hyperliquid if w.hyperliquid.is_some() => Ok(HYPERLIQUID_AGENT),
            VenueId::Hyperliquid if w.can_sign => Err(Error::NotOnboarded),
            _ => Ok(MAIN),
        }
    }

    /// For the order log.
    pub(crate) fn wallet_name(&self) -> Option<String> {
        self.wallet().pubkey.map(|p| p.to_string())
    }

    /// Every order Desk sent and what came of it, newest first.
    pub async fn order_log(&self) -> Result<Vec<OrderLogEntry>> {
        let read = self.order_log.read().await;
        read.ok_or_else(|| Error::Other("the order log could not be read".into()))
    }

    /// `venue` for something that trades by itself: its orders are logged too.
    pub(crate) fn logged(&self, venue: Arc<dyn Venue>, from: OrderFrom) -> Arc<dyn Venue> {
        Arc::new(Logged {
            venue,
            log: self.order_log.clone(),
            from,
            wallet: self.wallet_name(),
        })
    }

    pub async fn place_order(&self, venue: VenueId, req: &OrderRequest) -> Result<SentOrder> {
        let line = self.order_log.start_order(self.wallet_name(), venue, req);
        let sent = self.send_order(venue, req).await;
        line.sent(&sent);
        sent
    }

    async fn send_order(&self, venue: VenueId, req: &OrderRequest) -> Result<SentOrder> {
        if opens(req) {
            self.check_open()?;
        }
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?)
            .with_order_approval(&approval_id(venue, req)?)
            .for_one_action();
        let timed = TimedSigner::new(&s);
        let result = v.place_order(req, &timed).await?;
        self.note_terms(venue, req, &result);
        Ok(timed.sent(result))
    }

    /// Several orders for one click (scale): one signer, one result per request in order.
    pub async fn place_orders(
        &self,
        venue: VenueId,
        reqs: &[OrderRequest],
    ) -> Result<Vec<Result<OrderResult>>> {
        let start = |r| self.order_log.start_order(self.wallet_name(), venue, r);
        let lines: Vec<_> = reqs.iter().map(start).collect();
        let sent = self.send_orders(venue, reqs).await;
        for (i, line) in lines.into_iter().enumerate() {
            match sent.as_ref().map(|all| all.get(i)) {
                Ok(Some(r)) => line.order(r),
                Ok(None) => {}
                Err(e) => line.refused(e),
            }
        }
        sent
    }

    async fn send_orders(
        &self,
        venue: VenueId,
        reqs: &[OrderRequest],
    ) -> Result<Vec<Result<OrderResult>>> {
        if reqs.iter().any(opens) {
            self.check_open()?;
        }
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        let placed = v.place_orders(reqs, &s).await;
        for (req, r) in reqs.iter().zip(&placed) {
            if let Ok(r) = r {
                self.note_terms(venue, req, r);
            }
        }
        Ok(placed)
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
        let signer: Arc<dyn Signer> = Arc::new(self.signer(self.trade_key(venue)?).await?);
        Ok(Exec {
            venue: self.logged(v, OrderFrom::Algo),
            signer,
            owner,
            rules,
        })
    }

    pub async fn algo_start(&self, spec: AlgoSpec) -> Result<AlgoState> {
        if !spec.reduce_only {
            self.check_open()?;
        }
        let exec = self.algo_exec(spec.venue, &spec.symbol).await?;
        self.algos.start(spec, exec).await
    }

    pub async fn algo_resume(&self, id: &str) -> Result<AlgoState> {
        let spec = self
            .algos
            .get(id)
            .ok_or_else(|| Error::Other(format!("no algo {id}")))?
            .spec;
        if !spec.reduce_only {
            self.check_open()?;
        }
        let exec = self.algo_exec(spec.venue, &spec.symbol).await?;
        self.algos.resume(id, exec).await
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
            venue: self.logged(self.pair_venue(leg.venue)?, OrderFrom::Pair),
            signer: Arc::new(self.signer(self.trade_key(leg.venue)?).await?),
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
        if let Err(e) = files::save(&self.wallet_dir().join(PAIRS_FILE), &all) {
            tracing::warn!(error = %e, "pairs not saved");
        }
        self.emit(StreamEvent::Pair(p.clone()));
    }

    /// Checks both venues, then sends both legs at once. Returns the settled pair (also
    /// streamed as `pair` events while it runs).
    pub async fn pair_open(&self, spec: PairSpec) -> Result<PairState> {
        self.check_open()?;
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
        // its pairs belong to the wallet in use now; next round if that is changing
        let Ok(_held) = self.hold() else {
            return;
        };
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
                        Ok(c) if c.status == PairStatus::Closed => {
                            tracing::info!(id = %c.id, "pair auto-closed");
                        }
                        Ok(c) => self.notice(format!(
                            "The {} pair did not close by itself: {}",
                            c.short.symbol,
                            c.message.unwrap_or_else(|| "check both positions".into())
                        )),
                        // Retried next hour (e.g. signer locked).
                        Err(e) => self.notice(format!(
                            "The {} pair could not close by itself: {e}. Desk tries again in an \
                             hour",
                            p.short.symbol
                        )),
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
        let what = format!("order {venue_order_id}");
        let line = self.log_start(venue, OrderAction::Cancel, Some(symbol), what);
        let r = async {
            let v = self.venue(venue)?;
            let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
            let timed = TimedSigner::new(&s);
            let r = v.cancel_order(symbol, venue_order_id, &timed).await;
            line.took(&timed);
            r
        }
        .await;
        line.cancelled(venue_order_id, &r);
        r
    }

    pub async fn set_position_tpsl(
        &self,
        venue: VenueId,
        symbol: &str,
        side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
    ) -> Result<()> {
        let what = describe_stops(side, take_profit, stop_loss);
        let line = self.log_start(venue, OrderAction::SetStops, Some(symbol), what);
        let r = async {
            let v = self.venue(venue)?;
            let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
            let timed = TimedSigner::new(&s);
            let set = v.set_position_tpsl(symbol, side, take_profit, stop_loss, &timed);
            let r = set.await;
            line.took(&timed);
            r
        }
        .await;
        line.done(&r, |()| None);
        r
    }

    pub async fn cancel_all(&self, venue: VenueId, symbol: Option<&str>) -> Result<u32> {
        let line = self.log_start(
            venue,
            OrderAction::CancelAll,
            symbol,
            "all open orders".into(),
        );
        let r = async {
            let v = self.venue(venue)?;
            let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
            let timed = TimedSigner::new(&s);
            let r = v.cancel_all(symbol, &timed).await;
            line.took(&timed);
            r
        }
        .await;
        line.done(&r, |n| Some(format!("{n} cancelled")));
        r
    }

    pub(crate) fn log_start(
        &self,
        venue: VenueId,
        action: OrderAction,
        symbol: Option<&str>,
        what: String,
    ) -> Started {
        (self.order_log).start(self.wallet_name(), venue, action, symbol, what)
    }

    pub async fn leverage(&self, venue: VenueId, symbol: &str) -> Result<Option<u32>> {
        let v = self.venue(venue)?;
        match self.owner() {
            Ok(owner) => v.leverage(&owner, symbol).await,
            Err(_) => Ok(None),
        }
    }

    pub async fn order_status(
        &self,
        venue: VenueId,
        client_id: &str,
    ) -> Result<Option<OrderResult>> {
        let found = self
            .venue(venue)?
            .order_status(&self.owner()?, client_id)
            .await?;
        (self.order_log).found(self.wallet_name(), venue, client_id, found.as_ref());
        Ok(found)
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
            hyperliquid: w.hyperliquid,
            hyperliquid_pending: w.hyperliquid_pending,
            saved: w.saved.map(|p| p.to_string()),
            saved_kind: w.saved.map(|_| {
                if w.saved_can_sign {
                    WalletKind::Key
                } else {
                    WalletKind::WatchOnly
                }
            }),
            wallets: w.all,
            storage: if self.wallets.is_in_keychain(&self.active_id()) {
                WalletStorage::Keychain
            } else {
                WalletStorage::File
            },
            password_set: self.wallets.file.is_set_up(),
            touch_id: self.wallets.file.touch_id(),
        }
    }

    /// Reads wallet `id` as it is stored now.
    async fn read_stored(&self, id: &str, keys: &Keystore) -> Result<Wallet> {
        let (keys, root, dir) = (keys.clone(), self.data_dir.clone(), self.wallets.dir(id));
        let w = blocking(move || read_wallet(&keys, &root, &dir)).await?;
        Ok(Wallet {
            all: self.wallets.list(id),
            ..w
        })
    }

    /// Re-read the wallet in use (a key or venue link of it changed).
    async fn reload_wallet(&self) -> Result<WalletStatus> {
        let w = self.read_stored(&self.active_id(), &self.keys()).await?;
        self.apply_wallet(w);
        Ok(self.wallet_status())
    }

    /// On owner change resets the desk and re-routes account streams.
    fn apply_wallet(&self, w: Wallet) {
        let old = std::mem::replace(
            &mut *self.wallet.write().unwrap_or_else(|e| e.into_inner()),
            w.clone(),
        );
        self.setup.pacifica_main(w.agent.and(w.pubkey));
        self.setup.hyperliquid_user(w.hyperliquid.clone());
        if old.pubkey != w.pubkey {
            self.guard.forget_unread();
            let d = {
                let mut acc = lock(&self.accounts);
                acc.reset(no_key_status(&w));
                acc.desk()
            };
            self.emit(StreamEvent::Desk(d));
            self.route();
        }
    }

    /// Runs `f` with nothing signing, no algo running and no account read under way.
    async fn change_wallet<T>(&self, f: impl AsyncFnOnce() -> Result<T>) -> Result<T> {
        // only this wallet's key can turn it off
        self.rest_dead_man().await;
        let _exclusive = self.exclusive().await?;
        let _reads = tokio::time::timeout(READS_WAIT, self.reads.write())
            .await
            .map_err(|_| refuse("wallet_busy", "A venue is slow to answer. Try again"))?;
        f().await
    }

    /// Makes `id` the wallet in use. Only inside `change_wallet`. Everything that can fail comes
    /// first: keys, folder and what the UI shows change together or not at all.
    async fn activate(&self, id: String) -> Result<WalletStatus> {
        let keys = self.wallets.keystore(&id);
        let w = self.read_stored(&id, &keys).await?;
        let had_streams = self.stop_streams().await;
        self.lock();
        {
            let mut active = self.active.write().unwrap_or_else(|e| e.into_inner());
            self.save_algos_to(&active.dir);
            let dir = self.wallets.dir(&id);
            let (algos, mut notices) = load_algos(&dir);
            self.algos.replace(algos);
            let (pairs, problem) = load_pairs(&dir);
            *lock(&self.pairs) = pairs;
            notices.extend(problem);
            notices.into_iter().for_each(|n| self.notice(n));
            *active = Active { id, keys, dir };
            self.apply_wallet(w);
        }
        if had_streams && let Some(app) = self.me.upgrade() {
            app.start_streams();
        }
        Ok(self.wallet_status())
    }

    fn check_known(&self, id: &str) -> Result<()> {
        if self.wallet().all.iter().any(|w| w.id == id) {
            return Ok(());
        }
        Err(refuse(
            "wallet_unknown",
            "That wallet is no longer on this Mac",
        ))
    }

    /// Uses another wallet. `pause`: the user agreed to pause this one's running algos.
    pub async fn wallet_switch(&self, id: String, pause: bool) -> Result<WalletStatus> {
        self.check_known(&id)?;
        if pause {
            self.pause_algos().await;
        }
        self.change_wallet(async || {
            self.wallets.update(|s| s.active.clone_from(&id))?;
            set_disconnected(&self.data_dir, false)?;
            self.activate(id).await
        })
        .await
    }

    pub async fn wallet_rename(&self, id: &str, name: &str) -> Result<WalletStatus> {
        let name = check_wallet_name(name)?;
        let _held = self.hold()?;
        self.check_known(id)?;
        self.wallets
            .update(|s| s.wallets.entry(id.to_owned()).or_default().name = name)?;
        self.reload_wallet().await
    }

    /// The user typed words of the new wallet's phrase, or has its exported key.
    pub async fn wallet_phrase_confirmed(&self) -> Result<WalletStatus> {
        let _held = self.hold()?;
        let id = self.active_id();
        self.wallets.update(|s| {
            if let Some(m) = s.wallets.get_mut(&id) {
                m.needs_backup = false;
            }
        })?;
        self.reload_wallet().await
    }

    /// Stores a wallet with `put` and uses it. `name`: add it beside the others; None = the
    /// first wallet (fails when there is one).
    async fn add_wallet(
        &self,
        name: Option<String>,
        pubkey: Option<Pubkey>,
        needs_backup: bool,
        put: impl FnOnce(&Keystore) -> Result<()> + Send + 'static,
    ) -> Result<WalletStatus> {
        let name = name.map(|n| check_wallet_name(&n)).transpose()?;
        self.change_wallet(async || {
            let is_adding = name.is_some();
            let id = match is_adding {
                true => self.wallets.free_id()?,
                false => self.active_id(),
            };
            if let Some(pk) = pubkey.map(|p| p.to_string())
                && let Some(twin) = self.wallets.list(&id).iter().find(|w| w.pubkey == pk)
                && is_adding
            {
                return Err(refuse(
                    "wallet_exists",
                    format!("This wallet is already here as \"{}\"", twin.name),
                ));
            }
            let (keys, dir) = (self.wallets.keystore(&id), self.wallets.dir(&id));
            let to = keys.clone();
            blocking(move || {
                // an empty place may still hold files of a wallet an older Desk removed
                if !to.has_pubkey(MAIN)? {
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| Error::Other(format!("wallet folder: {e}")))?;
                    forget_wallet_files(&dir)?;
                }
                put(&to)?;
                forget_pubkeys(&dir);
                Ok(())
            })
            .await?;
            // The key is stored, so from here nothing may hide it (or its phrase) from the user.
            let listed = self.wallets.update(|s| {
                s.active.clone_from(&id);
                let meta = s.wallets.entry(id.clone()).or_default();
                if let Some(name) = name {
                    meta.name = name;
                }
                meta.needs_backup = needs_backup;
            });
            for r in [listed, set_disconnected(&self.data_dir, false)] {
                if let Err(e) = r {
                    tracing::warn!(error = %e, "new wallet's name or place not saved");
                }
            }
            self.activate(id).await
        })
        .await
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
        self.change_wallet(async || {
            set_disconnected(&self.data_dir, true)?;
            self.activate(self.active_id()).await
        })
        .await
    }

    /// With no `name`: reconnects a stored wallet if there is one (no phrase). Otherwise makes a
    /// new one from a 12-word phrase, shown once, in the encrypted file (setting `password` on
    /// first use). A `name` always makes a new one, beside the others.
    pub async fn wallet_create(
        &self,
        password: Password,
        touch_id: bool,
        name: Option<String>,
    ) -> Result<WalletCreated> {
        if name.is_none() {
            if disconnected(&self.data_dir) {
                self.change_wallet(async || {
                    set_disconnected(&self.data_dir, false)?;
                    self.activate(self.active_id()).await
                })
                .await?;
            }
            let status = self.wallet_status_fresh().await?;
            if status.kind != WalletKind::None {
                return Ok(WalletCreated {
                    status,
                    phrase: None,
                });
            }
        }
        let phrase = Arc::new(Mutex::new(None));
        let out = phrase.clone();
        let file = self.wallets.file.clone();
        let status = self
            .add_wallet(name, None, true, move |k| {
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
        name: Option<String>,
    ) -> Result<WalletStatus> {
        let file = self.wallets.file.clone();
        let pubkey = desk_signer::pubkey_of(&desk_signer::parse_secret(&secret)?);
        self.add_wallet(name, Some(pubkey), false, move |k| {
            ready_file(&file, &password, touch_id)?;
            k.import(MAIN, &secret).map(drop)
        })
        .await
    }

    /// Watch-only: no password needed.
    pub async fn wallet_watch(&self, pubkey: String, name: Option<String>) -> Result<WalletStatus> {
        let pk = Pubkey::from_base58(pubkey.trim())?;
        self.add_wallet(name, Some(pk), false, move |k| {
            k.import_watch_only(MAIN, &pubkey).map(drop)
        })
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

    /// Removes the wallet in use (`shown`: the one the user confirmed): its main key or
    /// watch-only pubkey, trade keys and venue links. A signing wallet asks first (Touch ID or
    /// password). The next one takes its place; after the last, the encrypted file goes too, so
    /// the next wallet sets a new password.
    pub async fn wallet_delete(
        &self,
        password: Option<Password>,
        shown: Option<&str>,
    ) -> Result<WalletStatus> {
        self.change_wallet(async || {
            self.check_shown(shown)?;
            let (id, keys, dir) = (self.active_id(), self.keys(), self.wallet_dir());
            let in_keychain = self.wallets.is_in_keychain(&id);
            let file = self.wallets.file.clone();
            blocking(move || {
                if keys.can_sign(MAIN)? {
                    keys.confirm(password.as_deref().map(String::as_str))?;
                }
                forget_wallet_files(&dir)?;
                keys.delete(PACIFICA_AGENT)?;
                keys.delete(HYPERLIQUID_AGENT)?;
                keys.delete(HYPERLIQUID_PENDING)?;
                keys.delete(MAIN)?;
                if !in_keychain && !keys.has_pubkey(MAIN)? && file.is_empty() {
                    file.destroy()?;
                }
                Ok(())
            })
            .await?;
            if in_keychain {
                *lock(&self.wallets.legacy) = None;
            }
            // nothing left for `activate` to save under the removed wallet
            self.algos.replace(vec![]);
            let next = self.wallets.list("").into_iter().next();
            let next = next.map_or_else(|| wallets::FIRST.into(), |w| w.id);
            let listed = self.wallets.update(|s| {
                s.wallets.remove(&id);
                s.active.clone_from(&next);
            });
            if let Err(e) = listed {
                tracing::warn!(error = %e, "removed wallet's name kept");
            }
            set_disconnected(&self.data_dir, false)?;
            self.activate(next).await
        })
        .await
    }

    pub async fn wallet_change_password(&self, old: Password, new: Password) -> Result<()> {
        let file = self.wallets.file.clone();
        blocking(move || file.change_password(&old, &new)).await
    }

    /// Touch ID on needs the password once; off drops the Keychain copy of the file key.
    pub async fn wallet_set_touch_id(
        &self,
        enabled: bool,
        password: Password,
    ) -> Result<WalletStatus> {
        let file = self.wallets.file.clone();
        blocking(move || file.set_touch_id(enabled, &password)).await?;
        Ok(self.wallet_status())
    }

    /// Moves a Keychain wallet into the encrypted file: one Touch ID, checked before the
    /// Keychain copy is deleted.
    pub async fn wallet_migrate(&self, password: Password, touch_id: bool) -> Result<WalletStatus> {
        self.change_wallet(async || {
            let legacy = lock(&self.wallets.legacy)
                .clone()
                .ok_or_else(|| Error::Signer("wallet is already in the encrypted file".into()))?;
            let file = self.wallets.file.clone();
            let dest = self.wallets.file_keys().clone();
            blocking(move || {
                ready_file(&file, &password, touch_id)?;
                legacy.migrate_into(&dest, &password)?;
                // not approved, so not worth moving: the user starts that step again
                legacy.delete(HYPERLIQUID_PENDING)
            })
            .await?;
            *lock(&self.wallets.legacy) = None;
            forget_pubkeys(&self.data_dir);
            self.activate(self.active_id()).await
        })
        .await
    }

    /// SOL and USDC held by the wallet itself (works watch-only). Errors with no wallet.
    pub async fn wallet_balances(&self) -> Result<WalletBalances> {
        let _read = self.reads.read().await;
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
        let kind = if deposit {
            MoveKind::Deposit
        } else {
            MoveKind::Withdrawal
        };
        let run = self.setup.phoenix_funds(deposit, asset, amount, &s);
        self.recorded(kind, VenueId::Phoenix, asset, amount, run, |sig| {
            Some(sig.clone())
        })
        .await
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
            forget_pubkeys(&self.wallet_dir());
        }
        self.reload_wallet().await
    }

    fn needs_signing_wallet(&self) -> Result<()> {
        if self.wallet().can_sign {
            return Ok(());
        }
        Err(Error::Signer("connect a wallet that can sign first".into()))
    }

    /// Makes an API wallet key in the vault (replacing one still waiting) and returns its address
    /// in the status. The key itself is never shown. Always a new key: Hyperliquid says never to
    /// approve an address twice, because old signed actions could be replayed.
    pub async fn hyperliquid_start(&self) -> Result<WalletStatus> {
        self.needs_signing_wallet()?;
        let _one = self.hyperliquid_setup.lock().await;
        let (keys, path) = (
            self.keys(),
            self.wallet_dir().join(HYPERLIQUID_PENDING_FILE),
        );
        blocking(move || {
            keys.delete(HYPERLIQUID_PENDING)?;
            save_text(&path, &keys.create_evm()?)
        })
        .await?;
        self.reload_wallet().await
    }

    /// Asks Hyperliquid (read-only) about the waiting API wallet and links it once approved.
    /// With none waiting, checks that the linked one still works.
    pub async fn hyperliquid_check(&self, accept: Option<&str>) -> Result<HyperliquidCheck> {
        self.needs_signing_wallet()?;
        let _one = self.hyperliquid_setup.lock().await;
        let w = self.wallet();
        let read = |name: &str| std::fs::read_to_string(self.wallet_dir().join(name)).ok();
        let is_pending = w.hyperliquid_pending.is_some();
        let agent = match w.hyperliquid_pending {
            Some(a) => a,
            None if w.hyperliquid.is_none() => return Err(Error::NotOnboarded),
            None => match read(HYPERLIQUID_AGENT_FILE) {
                Some(a) => a,
                // linked before Desk kept the address
                None => return Ok(self.linked(None)),
            },
        };
        let (account, expires_at) = match self.setup.hyperliquid_approval(&agent).await? {
            Approval::Unknown if is_pending => return Ok(HyperliquidCheck::Waiting),
            Approval::Unknown => return Ok(HyperliquidCheck::Expired),
            Approval::NotAnAgent => return Ok(HyperliquidCheck::Unusable),
            Approval::Approved { valid_until, .. }
                if valid_until.is_some_and(|t| t <= unix_ms()) =>
            {
                return Ok(HyperliquidCheck::Expired);
            }
            Approval::Approved {
                account,
                valid_until,
            } => (account, valid_until),
        };
        let is_other = read(HYPERLIQUID_FILE).is_some_and(|a| !a.eq_ignore_ascii_case(&account));
        if is_other && accept != Some(account.as_str()) {
            return Ok(HyperliquidCheck::OtherAccount { account });
        }
        if is_pending {
            self.use_hyperliquid_key(account, agent, |k| {
                k.promote(HYPERLIQUID_PENDING, HYPERLIQUID_AGENT)
            })
            .await?;
        }
        Ok(self.linked(expires_at))
    }

    fn linked(&self, expires_at: Option<i64>) -> HyperliquidCheck {
        HyperliquidCheck::Linked {
            wallet: Box::new(self.wallet_status()),
            expires_at,
        }
    }

    /// Stores a pasted Hyperliquid API wallet key (replacing an earlier one) and trades for the
    /// account it was approved by. Checked with the venue before anything is saved.
    pub async fn hyperliquid_link(&self, secret: Password) -> Result<WalletStatus> {
        self.needs_signing_wallet()?;
        let _one = self.hyperliquid_setup.lock().await;
        let seed = desk_signer::parse_evm_secret(&secret)?;
        let agent = desk_signer::evm_address(&seed)?;
        let account = match self.setup.hyperliquid_approval(&agent).await? {
            Approval::Approved { valid_until, .. }
                if valid_until.is_some_and(|t| t <= unix_ms()) =>
            {
                return Err(refuse(
                    "agent_gone",
                    "This API wallet's approval has expired. Create a new one",
                ));
            }
            Approval::Approved { account, .. } => account,
            Approval::Unknown => {
                return Err(refuse(
                    "unknown_agent",
                    "Hyperliquid doesn't know this key. Approve it at app.hyperliquid.xyz/API first",
                ));
            }
            // Its key could withdraw, so Desk must not hold it.
            Approval::NotAnAgent => {
                return Err(refuse(
                    "not_an_agent",
                    "This is a main wallet's key. Create an API wallet and paste that key instead",
                ));
            }
        };
        self.use_hyperliquid_key(account, agent, move |k| k.import_evm(&seed).map(drop))
            .await
    }

    /// Swaps the trading key: the old one goes first, so a key never pairs with another
    /// account's address. `put` stores the new one.
    async fn use_hyperliquid_key(
        &self,
        account: String,
        agent: String,
        put: impl FnOnce(&Keystore) -> Result<()> + Send + 'static,
    ) -> Result<WalletStatus> {
        self.rest_dead_man().await;
        let (keys, dir) = (self.keys(), self.wallet_dir());
        blocking(move || {
            keys.delete(HYPERLIQUID_AGENT)?;
            save_text(&dir.join(HYPERLIQUID_FILE), &account)?;
            save_text(&dir.join(HYPERLIQUID_AGENT_FILE), &agent)?;
            put(&keys)?;
            keys.delete(HYPERLIQUID_PENDING)?;
            // an unlocked session doesn't hold the new key: the next unlock loads it
            keys.lock();
            Ok(())
        })
        .await?;
        self.reload_wallet().await
    }

    /// Forgets the API wallet key. Open orders and positions stay on Hyperliquid.
    pub async fn hyperliquid_unlink(&self) -> Result<WalletStatus> {
        let _one = self.hyperliquid_setup.lock().await;
        self.rest_dead_man().await;
        let keys = self.keys();
        blocking(move || {
            keys.delete(HYPERLIQUID_AGENT)?;
            keys.delete(HYPERLIQUID_PENDING)
        })
        .await?;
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
        let run = self.setup.pacifica_withdraw(&s, amount);
        let kind = MoveKind::Withdrawal;
        self.recorded(kind, VenueId::Pacifica, "USDC", amount, run, |()| None)
            .await
    }

    /// Pacifica USDC deposit from the main wallet. Main key, always Touch ID; sent once, an
    /// unconfirmed tx is `Unknown` and never retried.
    pub async fn pacifica_deposit(&self, amount: Decimal) -> Result<String> {
        let s = self.signer(MAIN).await?;
        let run = self.setup.pacifica_deposit(&s, amount);
        let kind = MoveKind::Deposit;
        self.recorded(kind, VenueId::Pacifica, "USDC", amount, run, |sig| {
            Some(sig.clone())
        })
        .await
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
