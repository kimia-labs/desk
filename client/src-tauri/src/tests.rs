//! Command-layer tests: fake venues, fake setup, real `Keystore` over an in-memory vault. No network.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_model::*;
use desk_signer::{FileVault, Keystore, Secret, SystemClock, Vault};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use zeroize::Zeroizing;

use crate::app::{App, KeyStores, Setup, batched_sink};
use crate::dto::*;
use desk_wire::{BATCH_EVERY, ErrorKind, Merged};

/// In-memory OS vault. Clones share storage: one "Keychain" across app restarts.
#[derive(Default, Clone)]
pub(crate) struct FakeVault(Arc<Mutex<HashMap<String, Vec<u8>>>>);

const PW: &str = "test password 123";

fn pw() -> Zeroizing<String> {
    Zeroizing::new(PW.into())
}

/// The app's stores over `os`: encrypted file in `dir`, no Keychain-era wallet.
fn stores(os: &FakeVault, dir: &std::path::Path) -> KeyStores {
    let file = FileVault::cheap(&dir.join("wallet.vault"), Box::new(os.clone())).unwrap();
    KeyStores {
        file_keys: Keystore::new(Box::new(file.clone()), Box::new(SystemClock)),
        file,
        legacy: None,
    }
}

impl Vault for FakeVault {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Secret::new))
    }
    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        self.0.lock().unwrap().insert(account.into(), data.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<()> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>> {
        Ok(Secret::new(plain.to_vec()))
    }
    fn open(&self, blob: &[u8], _reason: &str) -> Result<Secret<Vec<u8>>> {
        Ok(Secret::new(blob.to_vec()))
    }
}

struct FakeVenue {
    id: VenueId,
    /// First N `run` calls fail.
    fail_runs: usize,
    runs: AtomicUsize,
    subs: Mutex<Vec<Subscription>>,
    signed_by: Mutex<Vec<Pubkey>>,
    tpsl_calls: Mutex<Vec<TpslCall>>,
    cancel_all_calls: Mutex<Vec<Option<String>>>,
}

type TpslCall = (String, Side, Option<TpSl>, Option<TpSl>);

/// Stands in for the trait default on venues without TP/SL or cancel-all (Jupiter Predict).
fn unsupported(what: &str) -> Error {
    Error::Rejected {
        code: "unsupported".into(),
        message: format!("{what} not supported on this venue"),
    }
}

fn venue(id: VenueId, fail_runs: usize) -> Arc<FakeVenue> {
    Arc::new(FakeVenue {
        id,
        fail_runs,
        runs: AtomicUsize::new(0),
        subs: Mutex::default(),
        signed_by: Mutex::default(),
        tpsl_calls: Mutex::default(),
        cancel_all_calls: Mutex::default(),
    })
}

fn acct(venue: VenueId, equity: f64) -> VenueAccount {
    VenueAccount {
        venue,
        status: VenueStatus::Ok,
        equity_usd: equity,
        u_pnl: 1.0,
        positions: vec![],
        open_orders: vec![],
        collateral_usd: None,
        available_usd: None,
        margin_used_usd: None,
    }
}

#[async_trait]
impl Venue for FakeVenue {
    fn id(&self) -> VenueId {
        self.id
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![Market {
            id: format!("{}:SOL", self.id.as_str()),
            venue: self.id,
            kind: MarketKind::Perp,
            symbol: "SOL".into(),
            name: "SOL-PERP".into(),
            decimals: 2,
            tick: 0.01,
            lot: Some(0.01),
            min_size: Some(0.01),
            max_leverage: Some(10),
            event_id: None,
            isolated_only: false,
            min_notional_usd: None,
            costs: None,
            address: None,
            pool: None,
            image: None,
            coin_id: None,
            dex: None,
        }])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        if self.id == VenueId::JupiterPredict {
            return Err(Error::RateLimited {
                retry_after_ms: 1500,
            });
        }
        let l = |price| Level {
            price,
            size: 50.0,
            venue: self.id,
        };
        Ok(Book {
            bids: vec![l(99.0)],
            asks: vec![l(101.0)],
            updated_at: 1,
        })
    }
    async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
        Ok(vec![])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Ok(VenueAccount {
            available_usd: Some(500.0),
            ..acct(self.id, 10.0)
        })
    }
    async fn run(
        &self,
        mut subs: watch::Receiver<Vec<Subscription>>,
        _tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        if self.runs.fetch_add(1, Ordering::SeqCst) < self.fail_runs {
            return Err(Error::Network("down".into()));
        }
        loop {
            *self.subs.lock().unwrap() = subs.borrow_and_update().clone();
            if subs.changed().await.is_err() {
                return Ok(());
            }
        }
    }
    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        signer.sign(b"order", SignPurpose::Trade).await?;
        self.signed_by.lock().unwrap().push(signer.pubkey());
        Ok(OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: Some("1".into()),
            status: OrderStatus::Filled,
            filled_size: 1.0,
            avg_price: Some(100.0),
            tx_signature: None,
            message: None,
        })
    }
    async fn cancel_order(&self, _: &str, _: &str, signer: &dyn Signer) -> Result<()> {
        self.signed_by.lock().unwrap().push(signer.pubkey());
        Ok(())
    }
    async fn set_position_tpsl(
        &self,
        symbol: &str,
        side: Side,
        take_profit: Option<&TpSl>,
        stop_loss: Option<&TpSl>,
        signer: &dyn Signer,
    ) -> Result<()> {
        if self.id == VenueId::JupiterPredict {
            return Err(unsupported("TP/SL"));
        }
        self.signed_by.lock().unwrap().push(signer.pubkey());
        self.tpsl_calls.lock().unwrap().push((
            symbol.into(),
            side,
            take_profit.cloned(),
            stop_loss.cloned(),
        ));
        Ok(())
    }
    async fn cancel_all(&self, symbol: Option<&str>, signer: &dyn Signer) -> Result<u32> {
        if self.id == VenueId::JupiterPredict {
            return Err(unsupported("cancel all"));
        }
        self.signed_by.lock().unwrap().push(signer.pubkey());
        self.cancel_all_calls
            .lock()
            .unwrap()
            .push(symbol.map(Into::into));
        Ok(2)
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Ok(None)
    }
}

#[derive(Default)]
struct FakeSetup {
    bind_fails: AtomicBool,
    binds: Mutex<Vec<(Pubkey, Pubkey)>>,
    main: Mutex<Option<Pubkey>>,
    withdraws: Mutex<Vec<(Pubkey, Decimal)>>,
}

#[async_trait]
impl Setup for Arc<FakeSetup> {
    async fn phoenix_register(&self, main: &dyn Signer) -> Result<String> {
        Ok(format!("reg:{}", main.pubkey()))
    }
    async fn phoenix_funds(
        &self,
        deposit: bool,
        asset: &str,
        amount: Decimal,
        main: &dyn Signer,
    ) -> Result<String> {
        Ok(format!("{deposit}:{asset}:{amount}:{}", main.pubkey()))
    }
    async fn pacifica_bind_agent(&self, main: &dyn Signer, agent: &Pubkey) -> Result<()> {
        main.sign(b"bind", SignPurpose::Approve).await?;
        if self.bind_fails.load(Ordering::SeqCst) {
            return Err(Error::Rejected {
                code: "x".into(),
                message: "no".into(),
            });
        }
        self.binds.lock().unwrap().push((main.pubkey(), *agent));
        Ok(())
    }
    async fn pacifica_claim_access(&self, main: &dyn Signer, _: &str) -> Result<()> {
        main.sign(b"claim", SignPurpose::Approve).await.map(drop)
    }
    async fn pacifica_withdraw(&self, main: &dyn Signer, amount: Decimal) -> Result<()> {
        main.sign(b"withdraw", SignPurpose::Withdraw).await?;
        self.withdraws.lock().unwrap().push((main.pubkey(), amount));
        Ok(())
    }
    async fn pacifica_deposit(&self, main: &dyn Signer, amount: Decimal) -> Result<String> {
        main.sign(b"deposit", SignPurpose::Deposit).await?;
        self.withdraws
            .lock()
            .unwrap()
            .push((main.pubkey(), -amount));
        Ok("sig".into())
    }
    fn pacifica_main(&self, main: Option<Pubkey>) {
        *self.main.lock().unwrap() = main;
    }
    async fn jupiter_claim(&self, _: &str, _: &dyn Signer) -> Result<Option<String>> {
        Ok(None)
    }
    async fn wallet_balances(&self, _: &Pubkey) -> Result<(f64, f64)> {
        Ok((1.5, 42.0))
    }
    async fn jupiter_quote(
        &self,
        symbol: &str,
        _: OrderSide,
        _: Side,
        _: &Size,
    ) -> Result<PredictionQuote> {
        Ok(PredictionQuote {
            contracts: symbol.len() as f64,
            avg_price: 0.5,
            notional_usd: 1.0,
            protocol_fee_usd: 0.02,
            venue_fee_usd: 0.0,
            fee_usd: 0.02,
            total_usd: 1.02,
            slippage_bps: 0.0,
            max_payout_usd: 2.0,
            partial: false,
        })
    }
}

type Events = Arc<Mutex<Vec<StreamEvent>>>;

struct Rig {
    app: Arc<App>,
    venues: Vec<Arc<FakeVenue>>,
    setup: Arc<FakeSetup>,
    events: Events,
    dir: std::path::PathBuf,
}

fn temp_dir() -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "desk-app-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rig_with(fail_runs: usize, os: FakeVault, dir: std::path::PathBuf) -> Rig {
    rig_stores(fail_runs, stores(&os, &dir), dir)
}

fn rig_stores(fail_runs: usize, keys: KeyStores, dir: std::path::PathBuf) -> Rig {
    let venues = vec![
        venue(VenueId::Pacifica, fail_runs),
        venue(VenueId::Phoenix, 0),
        venue(VenueId::JupiterPredict, 0),
    ];
    let setup = Arc::new(FakeSetup::default());
    let dyn_venues: Vec<Arc<dyn Venue>> =
        venues.iter().map(|v| v.clone() as Arc<dyn Venue>).collect();
    let app = App::new(dyn_venues, Box::new(setup.clone()), keys, dir.clone());
    let events: Events = Arc::default();
    let sink = events.clone();
    app.stream_open(Box::new(move |e| sink.lock().unwrap().push(e)));
    Rig {
        app,
        venues,
        setup,
        events,
        dir,
    }
}

fn keys() -> FakeVault {
    FakeVault::default()
}

impl Rig {
    /// New wallet with Touch ID on (the fake "Touch ID" always succeeds), like the old Keychain.
    async fn create(&self) -> WalletStatus {
        self.app.wallet_create(pw(), true).await.unwrap().status
    }
}

fn rig() -> Rig {
    rig_with(0, keys(), temp_dir())
}

fn req() -> OrderRequest {
    OrderRequest {
        client_id: "c1".into(),
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        outcome: None,
        kind: OrderKind::Market {
            slippage_bps: Some(50),
        },
        size: Size::Base(Decimal::ONE),
        reduce_only: false,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    }
}

fn tp() -> TpSl {
    TpSl {
        trigger_price: Decimal::TEN,
        limit_price: None,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(10)).await;
}

#[test]
fn error_dto_maps_every_variant() {
    let cases = [
        (Error::Network("x".into()), "network"),
        (Error::Timeout, "timeout"),
        (
            Error::Http {
                status: 502,
                body: "bad".into(),
            },
            "http",
        ),
        (
            Error::RateLimited {
                retry_after_ms: 1500,
            },
            "rate_limited",
        ),
        (
            Error::Rejected {
                code: "42".into(),
                message: "margin".into(),
            },
            "rejected",
        ),
        (Error::GeoBlocked, "geo_blocked"),
        (Error::NotOnboarded, "not_onboarded"),
        (Error::Auth("k".into()), "auth"),
        (Error::Signer("cancelled".into()), "signer"),
        (Error::Decode("d".into()), "decode"),
        (Error::Unknown("u".into()), "unknown"),
        (Error::Other("o".into()), "other"),
    ];
    for (e, kind) in cases {
        let msg = match &e {
            Error::Rejected { message, .. } => message.clone(),
            e => e.to_string(),
        };
        let v = serde_json::to_value(ErrorDto::from(e)).unwrap();
        assert_eq!(v["kind"], kind);
        assert_eq!(v["message"], msg);
    }
    let v = serde_json::to_value(ErrorDto::from(Error::Rejected {
        code: "42".into(),
        message: "m".into(),
    }))
    .unwrap();
    assert_eq!(v, json!({"kind": "rejected", "message": "m", "code": "42"}));
    let v = serde_json::to_value(ErrorDto::from(Error::RateLimited {
        retry_after_ms: 1500,
    }))
    .unwrap();
    assert_eq!(v["retryAfterMs"], 1500);
    assert!(v.get("code").is_none());
    let v = serde_json::to_value(ErrorDto::from(Error::Http {
        status: 502,
        body: "b".into(),
    }))
    .unwrap();
    assert_eq!(v["code"], "502");
}

#[test]
fn ipc_json_shapes() {
    let ev = StreamEvent::from(Event::Book {
        market_id: "phoenix:SOL".into(),
        book: Book {
            bids: vec![],
            asks: vec![],
            updated_at: 5,
        },
    });
    assert_eq!(
        serde_json::to_value(ev).unwrap(),
        json!({"type": "book", "data": {"marketId": "phoenix:SOL", "book": {"bids": [], "asks": [], "updatedAt": 5}}})
    );
    let ev = StreamEvent::from(Event::Status {
        venue: VenueId::JupiterPredict,
        status: VenueStatus::NeedsKey,
    });
    assert_eq!(
        serde_json::to_value(ev).unwrap(),
        json!({"type": "status", "data": {"venue": "jupiter_predict", "status": "needs_key"}})
    );
    let subs: Vec<Sub> = serde_json::from_value(json!([
        {"type": "ticker", "venue": "phoenix", "symbol": "SOL"},
        {"type": "book", "venue": "merged", "symbol": "SOL", "depth": 10, "venues": ["pacifica"]},
        {"type": "book", "venue": "pacifica", "symbol": "BTC"},
        {"type": "candles", "venue": "pacifica", "symbol": "SOL", "interval": "1m"},
    ]))
    .unwrap();
    assert_eq!(
        subs[1],
        Sub::Book {
            venue: BookVenue::Merged(Merged::Merged),
            symbol: "SOL".into(),
            depth: Some(10),
            venues: Some(vec![VenueId::Pacifica])
        }
    );
    assert_eq!(
        subs[2],
        Sub::Book {
            venue: BookVenue::Venue(VenueId::Pacifica),
            symbol: "BTC".into(),
            depth: None,
            venues: None
        }
    );
    assert_eq!(
        serde_json::to_value(SecurityMode::Session { minutes: Some(15) }).unwrap(),
        json!({"mode": "session", "minutes": 15})
    );
    assert_eq!(
        serde_json::from_value::<desk_signer::TouchIdMode>(json!({"mode": "window", "minutes": 5}))
            .unwrap(),
        desk_signer::TouchIdMode::Session { minutes: Some(5) },
        "old saved pref (security.json) still loads"
    );
    let w = WalletStatus {
        kind: WalletKind::WatchOnly,
        pubkey: Some("x".into()),
        pacifica_agent: None,
        saved: None,
        saved_kind: None,
        storage: WalletStorage::Keychain,
        password_set: false,
        touch_id: true,
    };
    assert_eq!(
        serde_json::to_value(w).unwrap(),
        json!({"kind": "watch_only", "pubkey": "x", "storage": "keychain",
               "passwordSet": false, "touchId": true})
    );
}

#[tokio::test(start_paused = true)]
async fn routes_subscriptions_and_wallet_accounts() {
    let r = rig();
    r.app.start();
    r.app.stream_set(vec![
        Sub::Ticker {
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
        },
        Sub::Ticker {
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
        },
        Sub::Book {
            venue: BookVenue::Merged(Merged::Merged),
            symbol: "ETH".into(),
            depth: None,
            venues: None,
        },
        Sub::Candles {
            venue: VenueId::JupiterPredict,
            symbol: "m1".into(),
            interval: "1h".into(),
        },
    ]);
    settle().await;
    let subs = |i: usize| r.venues[i].subs.lock().unwrap().clone();
    let book = |s: &str| Subscription::Book { symbol: s.into() };
    assert_eq!(subs(0), vec![book("ETH")]);
    assert_eq!(
        subs(1),
        vec![
            Subscription::Ticker {
                symbol: "SOL".into()
            },
            book("ETH")
        ]
    );
    assert_eq!(
        subs(2),
        vec![Subscription::Candles {
            symbol: "m1".into(),
            interval: "1h".into()
        }],
        "merged books are perps only"
    );

    let pk = "11111111111111111111111111111111";
    let st = r.app.wallet_watch(pk.into()).await.unwrap();
    assert_eq!(st.kind, WalletKind::WatchOnly);
    settle().await;
    let owner = Subscription::Account {
        owner: Pubkey::from_base58(pk).unwrap(),
    };
    for i in 0..3 {
        assert_eq!(subs(i)[0], owner, "account streams for every venue");
    }
    r.app.stream_set(vec![Sub::Book {
        venue: BookVenue::Merged(Merged::Merged),
        symbol: "SOL".into(),
        depth: Some(5),
        venues: Some(vec![VenueId::Phoenix]),
    }]);
    settle().await;
    assert_eq!(subs(0), vec![owner.clone()]);
    assert_eq!(subs(1), vec![owner, book("SOL")]);
}

#[tokio::test(start_paused = true)]
async fn local_stream_ignores_cg_subs() {
    let r = rig();
    r.app.start();
    let ticker = Sub::Ticker {
        venue: VenueId::Phoenix,
        symbol: "SOL".into(),
    };
    r.app.stream_set(vec![
        Sub::PoolStats { pool: "P1".into() },
        Sub::Launches,
        ticker,
    ]);
    settle().await;
    let subs = |i: usize| r.venues[i].subs.lock().unwrap().clone();
    assert!(subs(0).is_empty());
    assert_eq!(
        subs(1),
        [Subscription::Ticker {
            symbol: "SOL".into()
        }]
    );
    assert!(subs(2).is_empty());
}

#[test]
fn merged_book_and_desk_events() {
    let r = rig();
    r.app.stream_set(vec![Sub::Book {
        venue: BookVenue::Merged(Merged::Merged),
        symbol: "SOL".into(),
        depth: Some(2),
        venues: None,
    }]);
    let lv = |price, venue| Level {
        price,
        size: 1.0,
        venue,
    };
    r.app.on_event(Event::Book {
        market_id: "phoenix:SOL".into(),
        book: Book {
            bids: vec![lv(99.0, VenueId::Phoenix)],
            asks: vec![lv(101.0, VenueId::Phoenix)],
            updated_at: 2,
        },
    });
    r.app.on_event(Event::Book {
        market_id: "pacifica:SOL".into(),
        book: Book {
            bids: vec![lv(99.0, VenueId::Pacifica), lv(98.0, VenueId::Pacifica)],
            asks: vec![lv(100.5, VenueId::Pacifica)],
            updated_at: 3,
        },
    });
    r.app.on_event(Event::Book {
        market_id: "pacifica:BTC".into(),
        book: Book {
            bids: vec![],
            asks: vec![],
            updated_at: 4,
        },
    });
    let merged: Vec<Book> = r
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Book(b) if b.market_id == "merged:SOL" => Some(b.book.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(merged.len(), 2);
    let last = &merged[1];
    assert_eq!(
        last.bids,
        vec![lv(99.0, VenueId::Pacifica), lv(99.0, VenueId::Phoenix)],
        "venue order, depth 2"
    );
    assert_eq!(
        last.asks,
        vec![lv(100.5, VenueId::Pacifica), lv(101.0, VenueId::Phoenix)]
    );
    assert_eq!(last.updated_at, 3);

    // Disconnected venue drops out of the merge.
    r.app.on_event(Event::Status {
        venue: VenueId::Phoenix,
        status: VenueStatus::Disconnected,
    });
    let ev = r.events.lock().unwrap().last().cloned().unwrap();
    assert!(
        matches!(ev, StreamEvent::Book(b) if b.market_id == "merged:SOL" && b.book.asks == vec![lv(100.5, VenueId::Pacifica)]),
        "emitted on disconnect"
    );
    r.app.on_event(Event::Book {
        market_id: "pacifica:SOL".into(),
        book: Book {
            bids: vec![],
            asks: vec![],
            updated_at: 6,
        },
    });
    let ev = r.events.lock().unwrap().last().cloned().unwrap();
    assert!(
        matches!(ev, StreamEvent::Book(b) if b.market_id == "merged:SOL" && b.book.asks.is_empty())
    );

    // Accounts feed the desk; unchanged snapshots don't re-emit.
    let desks = || {
        r.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, StreamEvent::Desk(_)))
            .count()
    };
    let before = desks();
    r.app
        .on_event(Event::Account(acct(VenueId::Pacifica, 50.0)));
    r.app
        .on_event(Event::Account(acct(VenueId::Pacifica, 50.0)));
    r.app.on_event(Event::Account(acct(VenueId::Phoenix, 25.0)));
    assert_eq!(desks(), before + 2);
    let d = r.app.desk();
    assert_eq!(d.total_equity_usd, 75.0);
    assert_eq!(d.u_pnl, 2.0);
    assert_eq!(d.venues.len(), 3);
}

#[tokio::test]
async fn trading_needs_a_signing_wallet() {
    let r = rig();
    let e = r
        .app
        .place_order(VenueId::Phoenix, &req())
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Signer(_)));
    assert!(matches!(
        r.app.account(VenueId::Phoenix).await,
        Err(Error::Auth(_))
    ));
    assert_eq!(r.app.desk().venues[0].status, VenueStatus::NeedsKey);

    r.app
        .wallet_watch("11111111111111111111111111111111".into())
        .await
        .unwrap();
    for e in [
        r.app
            .place_order(VenueId::Phoenix, &req())
            .await
            .unwrap_err(),
        r.app
            .cancel_order(VenueId::Pacifica, "SOL", "1")
            .await
            .unwrap_err(),
        r.app
            .set_position_tpsl(VenueId::Phoenix, "SOL", Side::Long, Some(&tp()), None)
            .await
            .unwrap_err(),
        r.app.cancel_all(VenueId::Phoenix, None).await.unwrap_err(),
        r.app.phoenix_register().await.unwrap_err(),
        r.app
            .phoenix_funds(false, "USDC", Decimal::ONE)
            .await
            .unwrap_err(),
        r.app.pacifica_bind_agent().await.unwrap_err(),
        r.app.jupiter_claim("p").await.unwrap_err(),
    ] {
        assert!(e.to_string().contains("watch-only"), "{e}");
        assert_eq!(ErrorDto::from(e).kind, ErrorKind::Signer);
    }
    // Reads work for watch-only and feed the desk.
    assert_eq!(
        r.app.account(VenueId::Phoenix).await.unwrap().equity_usd,
        10.0
    );
    assert_eq!(r.app.desk().total_equity_usd, 10.0);
    assert_eq!(
        r.app.order_status(VenueId::Phoenix, "c1").await.unwrap(),
        None
    );
    assert!(
        r.venues
            .iter()
            .all(|v| v.signed_by.lock().unwrap().is_empty())
    );
    assert!(matches!(
        ErrorDto::from(
            r.app
                .book(VenueId::JupiterPredict, "SOL")
                .await
                .unwrap_err()
        ),
        ErrorDto {
            kind: ErrorKind::RateLimited,
            retry_after_ms: Some(1500),
            ..
        }
    ));
}

#[tokio::test]
async fn orders_sign_with_main_or_pacifica_agent() {
    let r = rig();
    let st = r.create().await;
    assert_eq!(st.kind, WalletKind::Key);
    let main = Pubkey::from_base58(st.pubkey.as_deref().unwrap()).unwrap();
    assert_eq!(
        r.app.desk().venues[0].status,
        VenueStatus::Disconnected,
        "wallet set: waiting for data"
    );

    r.app.place_order(VenueId::Pacifica, &req()).await.unwrap();
    assert_eq!(*r.venues[0].signed_by.lock().unwrap(), vec![main]);

    // Failed bind: the new agent key is removed again.
    r.setup.bind_fails.store(true, Ordering::SeqCst);
    assert!(matches!(
        r.app.pacifica_bind_agent().await,
        Err(Error::Rejected { .. })
    ));
    assert_eq!(r.app.wallet_status().pacifica_agent, None);

    r.setup.bind_fails.store(false, Ordering::SeqCst);
    let st = r.app.pacifica_bind_agent().await.unwrap();
    let agent = Pubkey::from_base58(st.pacifica_agent.as_deref().unwrap()).unwrap();
    assert_eq!(*r.setup.binds.lock().unwrap(), vec![(main, agent)]);
    assert_eq!(*r.setup.main.lock().unwrap(), Some(main));
    // Withdraw signs with the main key even with an agent bound.
    r.app.pacifica_withdraw(Decimal::TEN).await.unwrap();
    // Deposit too: the agent key can't move funds (logged as a negative withdraw).
    r.app.pacifica_deposit(Decimal::TEN).await.unwrap();
    assert_eq!(
        *r.setup.withdraws.lock().unwrap(),
        vec![(main, Decimal::TEN), (main, -Decimal::TEN)]
    );

    r.app.place_order(VenueId::Pacifica, &req()).await.unwrap();
    r.app
        .cancel_order(VenueId::Pacifica, "SOL", "1")
        .await
        .unwrap();
    r.app.place_order(VenueId::Phoenix, &req()).await.unwrap();
    assert_eq!(
        *r.venues[0].signed_by.lock().unwrap(),
        vec![main, agent, agent]
    );
    assert_eq!(*r.venues[1].signed_by.lock().unwrap(), vec![main]);
    assert_eq!(
        r.app.phoenix_register().await.unwrap(),
        format!("reg:{main}")
    );
    assert_eq!(
        r.app
            .phoenix_funds(true, "USDC", Decimal::ONE)
            .await
            .unwrap(),
        format!("true:USDC:1:{main}")
    );

    // Delete removes both keys and resets the desk.
    r.app.on_event(Event::Account(acct(VenueId::Phoenix, 25.0)));
    let st = r.app.wallet_delete(None).await.unwrap();
    assert_eq!(
        st,
        WalletStatus {
            kind: WalletKind::None,
            pubkey: None,
            pacifica_agent: None,
            saved: None,
            saved_kind: None,
            storage: WalletStorage::File,
            password_set: false,
            touch_id: false,
        },
        "the encrypted file goes too: the next wallet sets a new password"
    );
    assert_eq!(*r.setup.main.lock().unwrap(), None);
    let d = r.app.desk();
    assert_eq!(d.total_equity_usd, 0.0);
    assert!(d.venues.iter().all(|v| v.status == VenueStatus::NeedsKey));
    assert!(matches!(
        r.events.lock().unwrap().last(),
        Some(StreamEvent::Desk(_))
    ));
}

#[tokio::test]
async fn tpsl_and_cancel_all_sign_with_trade_key() {
    let r = rig();
    let st = r.create().await;
    let main = Pubkey::from_base58(st.pubkey.as_deref().unwrap()).unwrap();
    let sl = TpSl {
        trigger_price: Decimal::ONE,
        limit_price: Some(Decimal::TWO),
    };

    r.app
        .set_position_tpsl(VenueId::Phoenix, "SOL", Side::Short, Some(&tp()), Some(&sl))
        .await
        .unwrap();
    assert_eq!(
        r.app
            .cancel_all(VenueId::Phoenix, Some("SOL"))
            .await
            .unwrap(),
        2
    );
    assert_eq!(r.app.cancel_all(VenueId::Phoenix, None).await.unwrap(), 2);
    let phoenix = &r.venues[1];
    assert_eq!(
        *phoenix.tpsl_calls.lock().unwrap(),
        vec![("SOL".into(), Side::Short, Some(tp()), Some(sl))]
    );
    assert_eq!(
        *phoenix.cancel_all_calls.lock().unwrap(),
        vec![Some("SOL".into()), None]
    );
    assert_eq!(*phoenix.signed_by.lock().unwrap(), vec![main; 3]);

    for e in [
        r.app
            .set_position_tpsl(VenueId::JupiterPredict, "x", Side::Long, None, None)
            .await
            .unwrap_err(),
        r.app
            .cancel_all(VenueId::JupiterPredict, None)
            .await
            .unwrap_err(),
    ] {
        let dto = ErrorDto::from(e);
        assert_eq!(dto.kind, ErrorKind::Rejected);
        assert_eq!(dto.code.as_deref(), Some("unsupported"));
    }
}

#[tokio::test]
async fn stored_wallet_is_found_and_never_replaced() {
    let dir = temp_dir();
    let st = stores(&keys(), &dir);
    st.file.init(PW, true).unwrap();
    let ks = st.file_keys.clone();
    let r = rig_stores(0, st, dir);
    // Stored after startup (as if the startup read failed): status must find it.
    let stored = ks.create(desk_signer::MAIN).unwrap().to_string();
    let found = r.app.wallet_status_fresh().await.unwrap();
    assert_eq!(found.pubkey.as_deref(), Some(stored.as_str()));
    // "Create" with a wallet present reconnects it instead of making a new one.
    let again = r.app.wallet_create(pw(), true).await.unwrap();
    assert_eq!(again.status.pubkey.as_deref(), Some(stored.as_str()));
    assert!(again.phrase.is_none(), "reconnect shows no phrase");
    // The cached pubkey must not outlive its key: remove + create shows the new one.
    r.app.wallet_delete(None).await.unwrap();
    let fresh = r.app.wallet_create(pw(), true).await.unwrap();
    assert_eq!(
        fresh.phrase.as_deref().map(|p| p.split(' ').count()),
        Some(12)
    );
    assert_ne!(fresh.status.pubkey.as_deref(), Some(stored.as_str()));
    assert_eq!(
        ks.pubkey(desk_signer::MAIN).unwrap().map(|p| p.to_string()),
        fresh.status.pubkey
    );
}

#[tokio::test]
async fn disconnect_keeps_the_key_and_connect_brings_it_back() {
    let ks = keys();
    let dir = temp_dir();
    let r = rig_with(0, ks.clone(), dir.clone());
    let made = r.create().await;
    let off = r.app.wallet_disconnect().await.unwrap();
    assert_eq!(off.kind, WalletKind::None);
    assert_eq!(off.saved, made.pubkey, "UI can offer to reconnect it");
    assert_eq!(off.saved_kind, Some(WalletKind::Key));
    assert!(
        r.app.wallet_export(None).await.is_ok(),
        "key still stored: Export first works while disconnected"
    );
    // Survives a restart.
    let restarted = rig_with(0, ks.clone(), dir);
    let st = restarted.app.wallet_status_fresh().await.unwrap();
    assert_eq!(
        (st.kind, st.saved.clone()),
        (WalletKind::None, made.pubkey.clone())
    );
    // Connect = the same wallet, never a new one.
    let back = restarted.create().await;
    assert_eq!((back.kind, back.pubkey), (WalletKind::Key, made.pubkey));
    assert!(back.saved.is_none() && back.saved_kind.is_none());
}

#[tokio::test]
async fn disconnected_watch_only_is_saved_as_watch_only() {
    let r = rig_with(0, keys(), temp_dir());
    let pk = Pubkey([7; 32]).to_string();
    r.app.wallet_watch(pk.clone()).await.unwrap();
    let off = r.app.wallet_disconnect().await.unwrap();
    assert_eq!(
        (off.saved, off.saved_kind),
        (Some(pk), Some(WalletKind::WatchOnly))
    );
    let back = r.create().await;
    assert_eq!(
        back.kind,
        WalletKind::WatchOnly,
        "reconnects, never a new key"
    );
}

#[tokio::test]
async fn wallet_import_export_and_security_persist() {
    let ks = keys();
    let dir = temp_dir();
    let r = rig_with(0, ks.clone(), dir.clone());
    let made = r.create().await;
    let secret = r.app.wallet_export(Some(pw())).await.unwrap();
    let import = |s: &str, p: &str| {
        r.app
            .wallet_import(Zeroizing::new(s.into()), Zeroizing::new(p.into()), true)
    };
    assert!(
        import(&secret, PW).await.is_err(),
        "existing key is never overwritten"
    );
    r.app.wallet_delete(Some(pw())).await.unwrap();
    assert!(import(&secret, "").await.is_err(), "empty password");
    assert_eq!(import(&secret, PW).await.unwrap().pubkey, made.pubkey);

    assert_eq!(
        r.app.security_get(),
        SecurityMode::Session { minutes: Some(30) },
        "default: session, 30 min idle"
    );
    assert!(
        r.app
            .security_set(SecurityMode::Session { minutes: Some(0) })
            .is_err()
    );
    r.app
        .security_set(SecurityMode::Session { minutes: Some(15) })
        .unwrap();
    // Session: one unlock, then status reports it until lock.
    r.app.session_unlock(Some(pw())).await.unwrap();
    assert!(r.app.session_status().unlocked);
    r.app.session_activity();
    r.app.lock();
    assert!(!r.app.session_status().unlocked);
    assert!(
        r.app
            .session_unlock(Some(Zeroizing::new("wrong password".into())))
            .await
            .is_err()
    );
    r.app.session_unlock(None).await.unwrap();
    assert!(r.app.session_status().unlocked, "Touch ID also unlocks");
    // Restart: mode and wallet come back.
    let r2 = rig_with(0, keys(), r.dir.clone());
    assert_eq!(
        r2.app.security_get(),
        SecurityMode::Session { minutes: Some(15) }
    );
    let r3 = rig_with(0, ks, dir);
    assert_eq!(r3.app.wallet_status().kind, WalletKind::Key);
}

#[tokio::test]
async fn backtest_checks_inputs_then_runs_in_background() {
    use desk_backtest::{BacktestEvent, RunSpec, RunStatus};

    let r = rig();
    let spec = |market: &str| RunSpec {
        strategy: "sma".into(),
        markets: vec![market.into()],
        interval: "1h".into(),
        from: 1_700_000_000,
        to: 1_700_036_000,
        capital: 1000.0,
        slippage_bps: 1.0,
    };
    let bts = crate::backtests::Backtests::new(&r.dir, "/usr/bin/true".into());
    let e = bts.start(&r.app, spec("pacifica:SOL"), |_| {}).await;
    assert!(
        format!("{e:?}").contains("strategy sma"),
        "no file yet: {e:?}"
    );
    bts.store().write_strategy("sma", "# ok").unwrap();

    let missing = crate::backtests::Backtests::new(&r.dir, "/nonexistent/python3".into());
    let e = missing.start(&r.app, spec("pacifica:SOL"), |_| {}).await;
    assert!(format!("{e:?}").contains("DESK_PYTHON"), "{e:?}");
    for bad in ["pacifica:NOPE", "kraken:SOL", "SOL"] {
        assert!(bts.start(&r.app, spec(bad), |_| {}).await.is_err(), "{bad}");
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let id = bts
        .start(&r.app, spec("pacifica:SOL"), move |e| {
            let _ = tx.send(e);
        })
        .await
        .unwrap();
    let summary = loop {
        if let Some(BacktestEvent::Done { summary }) = rx.recv().await {
            break *summary;
        }
    };
    assert_eq!(
        (summary.id.as_str(), summary.status),
        (id.as_str(), RunStatus::Failed)
    );
    assert_eq!(
        summary.error.unwrap().message,
        "pacifica:SOL: no candles in this range"
    );
    assert!(bts.cancel(&id).is_err(), "finished runs can't be cancelled");
    assert_eq!(bts.store().runs().len(), 1);
}

#[tokio::test]
async fn spot_backtests_need_a_server_url() {
    let r = rig();
    let bts = crate::backtests::Backtests::new(&r.dir, "/usr/bin/true".into());
    bts.store().write_strategy("sma", "# ok").unwrap();
    let spec = desk_backtest::RunSpec {
        strategy: "sma".into(),
        markets: vec!["solana:DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263".into()],
        interval: "1h".into(),
        from: 1_700_000_000,
        to: 1_700_036_000,
        capital: 1000.0,
        slippage_bps: 1.0,
    };
    let e = bts.start(&r.app, spec, |_| {}).await.unwrap_err();
    assert!(
        format!("{e:?}").contains("without a desk-server URL"),
        "{e:?}"
    );
}

#[tokio::test]
async fn strategy_watch_reports_external_saves_until_unwatched() {
    let r = rig();
    let bts = crate::backtests::Backtests::new(&r.dir, "/usr/bin/true".into());
    bts.store().write_strategy("w", "# v1").unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    bts.watch("w", move |ms| tx.send(ms).is_ok()).unwrap();
    assert!(bts.watch("../etc", |_| true).is_err(), "names are checked");
    let path = bts.store().strategy_path("w").unwrap();
    async fn save_and_wait(
        path: &std::path::Path,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<i64>,
    ) -> Option<i64> {
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::write(path, "# edited in VS Code").unwrap();
        tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .ok()
            .flatten()
    }
    assert!(save_and_wait(&path, &mut rx).await.expect("save seen") > 0);
    bts.unwatch();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(
        save_and_wait(&path, &mut rx).await,
        None,
        "no events after unwatch"
    );
}

#[tokio::test]
async fn prediction_quote_needs_no_wallet() {
    let r = rig();
    let q = r
        .app
        .prediction_quote(
            "POLY-1",
            OrderSide::Buy,
            Side::Yes,
            &Size::Usd(Decimal::TEN),
        )
        .await
        .unwrap();
    assert_eq!((q.contracts, q.fee_usd), (6.0, 0.02));
}

#[tokio::test]
async fn wallet_balances_need_a_wallet_and_work_watch_only() {
    let r = rig();
    assert!(matches!(r.app.wallet_balances().await, Err(Error::Auth(_))));
    r.app
        .wallet_watch(Pubkey([7; 32]).to_string())
        .await
        .unwrap();
    let b = r.app.wallet_balances().await.unwrap();
    assert_eq!((b.sol, b.usdc), (1.5, 42.0));
}

#[tokio::test]
async fn keychain_wallet_keeps_working_then_moves_to_the_file() {
    let dir = temp_dir();
    let legacy = Keystore::new(Box::new(keys()), Box::new(SystemClock));
    let main = legacy.create(desk_signer::MAIN).unwrap().to_string();
    let mut st = stores(&keys(), &dir);
    st.legacy = Some(legacy.clone());
    let r = rig_stores(0, st, dir);
    let before = r.app.wallet_status();
    assert_eq!(before.storage, WalletStorage::Keychain);
    assert_eq!(before.pubkey.as_deref(), Some(main.as_str()));
    r.app.place_order(VenueId::Phoenix, &req()).await.unwrap();

    let after = r.app.wallet_migrate(pw(), false).await.unwrap();
    assert_eq!(
        (after.storage, after.pubkey.as_deref(), after.password_set),
        (WalletStorage::File, Some(main.as_str()), true)
    );
    assert!(
        !legacy.has_pubkey(desk_signer::MAIN).unwrap(),
        "Keychain copy gone"
    );
    assert!(
        r.app.wallet_migrate(pw(), false).await.is_err(),
        "only once"
    );
    r.app.session_unlock(Some(pw())).await.unwrap();
    r.app.place_order(VenueId::Phoenix, &req()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn venue_run_restarts_with_backoff() {
    let r = rig_with(3, keys(), temp_dir());
    r.app.start();
    let runs = || r.venues[0].runs.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(runs(), 1);
    tokio::time::sleep(Duration::from_secs(1)).await; // t=1.5: retried after 1s
    assert_eq!(runs(), 2);
    tokio::time::sleep(Duration::from_secs(1)).await; // t=2.5: next retry at t=3 (2s backoff)
    assert_eq!(runs(), 2);
    tokio::time::sleep(Duration::from_secs(5)).await; // t=7.5: retries at 3 and 7
    assert_eq!(runs(), 4, "fourth run succeeds and stays up");
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(runs(), 4);
    let disconnects = r
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, StreamEvent::Status(s) if s.venue == VenueId::Pacifica && s.status == VenueStatus::Disconnected))
        .count();
    assert_eq!(disconnects, 3);
}

#[tokio::test(start_paused = true)]
async fn venue_restart_skips_backoff_and_reconnects_live_runs() {
    let r = rig_with(2, keys(), temp_dir());
    r.app.start();
    let runs = || r.venues[0].runs.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1500)).await; // failed at 0 and 1; next retry at 3
    assert_eq!(runs(), 2);
    r.app.venue_restart(VenueId::Pacifica).unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(runs(), 3, "restart cuts the backoff wait short");
    r.app.venue_restart(VenueId::Pacifica).unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(runs(), 4, "a healthy run is dropped and reconnected");
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(runs(), 4);
}

fn book_ev(market_id: &str, updated_at: i64) -> StreamEvent {
    StreamEvent::from(Event::Book {
        market_id: market_id.into(),
        book: Book {
            bids: vec![],
            asks: vec![],
            updated_at,
        },
    })
}

// Batch coalescing itself is tested in desk-wire.
fn parse_chunks(chunks: &[String]) -> Vec<serde_json::Value> {
    chunks
        .iter()
        .flat_map(|c| serde_json::from_str::<Vec<serde_json::Value>>(c).unwrap())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn batched_sink_sends_once_per_tick_and_stops_when_replaced() {
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let out = sent.clone();
    let (sink, pump) = batched_sink(move |json| out.lock().unwrap().push(json));
    let pump = tokio::spawn(pump);
    for i in 0..100 {
        sink(book_ev("phoenix:SOL", i));
    }
    tokio::time::sleep(BATCH_EVERY * 2).await;
    let msgs = parse_chunks(&sent.lock().unwrap());
    assert_eq!(msgs.len(), 1, "100 updates of one book → one event");
    assert_eq!(msgs[0]["data"]["book"]["updatedAt"], 99);
    drop(sink);
    tokio::time::sleep(BATCH_EVERY * 2).await;
    assert!(pump.is_finished());
}

// ---------- batches and algos ----------

#[tokio::test]
async fn place_orders_returns_one_outcome_per_request() {
    let r = rig();
    let st = r.create().await;
    let main = Pubkey::from_base58(st.pubkey.as_deref().unwrap()).unwrap();
    let mut second = req();
    second.client_id = "c2".into();
    let res = r
        .app
        .place_orders(VenueId::Phoenix, &[req(), second])
        .await
        .unwrap();
    let ids: Vec<String> = res.into_iter().map(|o| o.unwrap().client_id).collect();
    assert_eq!(ids, vec!["c1", "c2"]);
    assert_eq!(*r.venues[1].signed_by.lock().unwrap(), vec![main; 2]);

    let ok = serde_json::to_value(OrderOutcome::from(Ok(OrderResult {
        client_id: "c1".into(),
        venue_order_id: None,
        status: OrderStatus::Open,
        filled_size: 0.0,
        avg_price: None,
        tx_signature: None,
        message: None,
    })))
    .unwrap();
    assert_eq!(ok["result"]["clientId"], "c1");
    assert!(ok.get("error").is_none());
    let err = serde_json::to_value(OrderOutcome::from(Err(Error::Unknown("t".into())))).unwrap();
    assert_eq!(
        err,
        json!({"error": {"kind": "unknown", "message": "outcome unknown: t"}})
    );
}

fn twap_spec(size: &str) -> desk_engine::algo::AlgoSpec {
    use desk_engine::algo::*;
    AlgoSpec {
        venue: VenueId::Pacifica,
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        size: size.parse().unwrap(),
        reduce_only: false,
        kind: AlgoKind::Twap {
            schedule: Schedule {
                duration_secs: 600,
                slices: 2,
                jitter_pct: 0,
                irregular: false,
            },
            slice: TwapSlice::Market,
        },
    }
}

#[tokio::test]
async fn algos_need_a_signing_wallet() {
    let r = rig();
    r.app
        .wallet_watch("11111111111111111111111111111111".into())
        .await
        .unwrap();
    let e = r.app.algo_start(twap_spec("4")).await.unwrap_err();
    assert!(e.to_string().contains("watch-only"), "{e}");
    assert!(r.app.algo_list().is_empty());
}

#[tokio::test(start_paused = true)]
async fn algo_streams_follows_its_book_persists_and_restores_paused() {
    use desk_engine::algo::AlgoStatus;
    let dir = temp_dir();
    let r = rig_with(0, keys(), dir.clone());
    r.create().await;
    r.app.start();
    let s = r.app.algo_start(twap_spec("4")).await.unwrap();
    // The fake fills 1 per order: one slice in, then it waits 300s for the next.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let book = Subscription::Book {
        symbol: "SOL".into(),
    };
    assert!(
        r.venues[0].subs.lock().unwrap().contains(&book),
        "running algo keeps its book subscribed"
    );
    let streamed: Vec<_> = r
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Algo(a) if a.id == s.id => Some(a.clone()),
            _ => None,
        })
        .collect();
    assert!(streamed.last().is_some_and(|a| a.slices_done == 1));
    let v = serde_json::to_value(StreamEvent::Algo(streamed[0].clone())).unwrap();
    assert_eq!(v["type"], "algo");
    assert_eq!(v["data"]["spec"]["kind"]["type"], "twap");

    // Relaunch on the same data dir: back as paused, never trading on its own.
    let again = rig_with(0, keys(), dir);
    let restored = again.app.algo_list();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].id, s.id);
    assert_eq!(restored[0].status, AlgoStatus::Paused);
    assert_eq!(restored[0].filled, Decimal::ONE);

    r.app.algo_cancel(&s.id).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(r.app.algo_list()[0].status, AlgoStatus::Cancelled);
    assert!(
        !r.venues[0].subs.lock().unwrap().contains(&book),
        "book dropped once no algo needs it"
    );
    let saved: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(r.dir.join("algos.json")).unwrap()).unwrap();
    assert!(saved.is_empty(), "finished algos are not persisted");
}

fn pair_spec() -> desk_engine::pair::PairSpec {
    use desk_engine::pair::{PairLegSpec, PairSpec};
    let leg = |venue| PairLegSpec {
        venue,
        symbol: "SOL".into(),
    };
    PairSpec {
        long: leg(VenueId::Phoenix),
        short: leg(VenueId::Pacifica),
        size: Decimal::ONE,
        leverage: 3,
        max_slippage_bps: 50,
        auto_close: false,
        coin_id: None,
    }
}

#[tokio::test]
async fn pair_opens_streams_persists_closes_and_restores() {
    use desk_engine::pair::PairStatus;
    let dir = temp_dir();
    let r = rig_with(0, keys(), dir.clone());
    let e = r.app.pair_open(pair_spec()).await.unwrap_err();
    assert!(e.to_string().contains("no wallet"), "{e}");
    r.create().await;

    let p = r.app.pair_open(pair_spec()).await.unwrap();
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!((p.long.size, p.short.size), (Decimal::ONE, Decimal::ONE));
    let streamed: Vec<PairStatus> = r
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Pair(p) => Some(p.status),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, [PairStatus::Opening, PairStatus::Open]);
    let v = serde_json::to_value(StreamEvent::Pair(p.clone())).unwrap();
    assert_eq!(
        (v["type"].as_str(), v["data"]["status"].as_str()),
        (Some("pair"), Some("open"))
    );

    // Survives a restart as is.
    let again = rig_with(0, keys(), dir.clone());
    assert_eq!(again.app.pairs(), vec![p.clone()]);

    let closed = r.app.pair_close(&p.id).await.unwrap();
    assert_eq!(closed.status, PairStatus::Closed);
    let e = r.app.pair_close(&p.id).await.unwrap_err();
    assert!(e.to_string().contains("nothing to close"), "{e}");

    // A pair caught mid-open by a crash comes back Unhedged.
    let mut mid = p.clone();
    mid.status = PairStatus::Opening;
    std::fs::write(dir.join("pairs.json"), serde_json::to_vec(&[mid]).unwrap()).unwrap();
    let again = rig_with(0, keys(), dir);
    let restored = again.app.pairs();
    assert_eq!(restored[0].status, PairStatus::Unhedged);
    assert!(
        restored[0]
            .message
            .as_deref()
            .unwrap()
            .contains("check both")
    );
}

#[tokio::test]
async fn pair_open_refused_before_sending_when_checks_fail() {
    let r = rig();
    r.create().await;
    let mut spec = pair_spec();
    spec.leverage = 11; // fake markets allow 10x
    let e = r.app.pair_open(spec).await.unwrap_err();
    assert!(e.to_string().contains("allows 1–10x"), "{e}");
    let mut spec = pair_spec();
    spec.size = Decimal::from(20); // 2020 notional / 3x = 673 > 500 free
    let e = r.app.pair_open(spec).await.unwrap_err();
    assert!(e.to_string().contains("free margin"), "{e}");
    assert!(
        r.venues
            .iter()
            .all(|v| v.signed_by.lock().unwrap().is_empty())
    );
    assert!(r.app.pairs().is_empty());
}

/// Read-only: the Pacifica deposit tx as `pacifica_deposit` would send it, simulated unsigned
/// (sigVerify off) for a real USDC holder. `DEPOSITOR` = any wallet with ≥ 10 USDC and some SOL.
#[tokio::test]
#[ignore = "live mainnet RPC"]
async fn live_pacifica_deposit_simulates() {
    let rpc = std::env::var("RPC_URL").unwrap_or("https://api.mainnet-beta.solana.com".into());
    let who = Pubkey::from_base58(&std::env::var("DEPOSITOR").unwrap()).unwrap();
    let pacifica = desk_pacifica::Pacifica::new(desk_pacifica::Config::default());
    let phoenix = desk_phoenix::Phoenix::new(desk_phoenix::Config {
        rpc_url: rpc,
        ..Default::default()
    });
    let ix = crate::solana_ix(&pacifica.deposit_instruction(&who, Decimal::TEN).unwrap());
    let (units, _) = phoenix.simulate(&[ix], &who).await.unwrap();
    println!("deposit simulated ok: {units} CU");
}
