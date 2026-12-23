//! Runs against a fake venue and a fake `python` (a shell script that acts out what the first
//! line of `strategy.py` asks for), so spawn, timeout, cancel and results are tested for real.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Costs, Error, Event, FundingRate, Market, MarketKind, OrderRequest, OrderResult,
    Pubkey, Result, Signer, Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use tokio::sync::{mpsc, watch};

use crate::store::{KEEP_DATA_RUNS, KEEP_RUNS, new_run_id};
use crate::*;

const H: i64 = 3600;
const FROM: i64 = 1_700_000_000 / H * H;

/// Acts out `# ok`, `# error`, `# crash`, `# hang` or `# net <port>` from strategy.py.
const FAKE_PYTHON: &str = r#"#!/bin/sh
for dir; do :; done
set -- $(head -1 "$dir/strategy.py")
case "$2" in
ok)
  echo '{"progress":0.5}'
  echo "files: $(ls "$dir/data" | tr '\n' ' ')"
  echo "first: $(sed -n 2p "$dir/data/pacifica-BTC.csv")"
  echo "funding: $(sed -n 2p "$dir/data/pacifica-BTC.funding.csv")"
  echo "spec: $(grep -c takerFee "$dir/spec.json")"
  echo '{"stats":{"netPnl":12.5,"returnPct":0.0125,"maxDrawdown":0.02,"trades":1,"fees":0.4,"funding":-0.1,"exposure":0.5},"trades":[{"market":"pacifica:BTC","side":"long","size":0.1,"entryTime":1,"entryPrice":100,"exitTime":2,"exitPrice":110,"pnl":0.5,"fees":0.4,"funding":-0.1}],"equity":[{"time":1,"equity":1000},{"time":2,"equity":1012.5}]}' > "$dir/result.json"
  ;;
error)
  echo '{"message":"NameError: name x is not defined","line":7,"trace":"Traceback..."}' > "$dir/error.json"
  exit 1 ;;
crash)
  echo "Segmentation fault in numpy" >&2
  exit 3 ;;
hang)
  sleep 30 &
  echo $! > "$dir/child.pid"
  wait ;;
net)
  /usr/bin/nc -z -w 2 127.0.0.1 "$3"
  echo '{"stats":{"netPnl":0,"returnPct":0,"maxDrawdown":0,"trades":0,"fees":0,"funding":0,"exposure":0},"trades":[],"equity":[]}' > "$dir/result.json" ;;
esac
"#;

struct FakeVenue {
    /// The first N candle calls are rate limited.
    limited: AtomicU32,
}

#[async_trait]
impl Venue for FakeVenue {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Err(Error::Other("unused".into()))
    }
    async fn candles(&self, symbol: &str, _: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        if self.limited.load(Ordering::SeqCst) > 0 {
            self.limited.fetch_sub(1, Ordering::SeqCst);
            return Err(Error::RateLimited { retry_after_ms: 10 });
        }
        if symbol == "EMPTY" {
            return Ok(vec![]);
        }
        Ok((from..=to).step_by(H as usize).map(bar).collect())
    }
    async fn funding_history(&self, symbol: &str, from: i64, _: i64) -> Result<Vec<FundingRate>> {
        if symbol == "ETH" {
            return Err(Error::Rejected {
                code: "unsupported".into(),
                message: "no history".into(),
            });
        }
        Ok(vec![FundingRate {
            time: from,
            rate: 0.0001,
        }])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(Error::NotOnboarded)
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn place_order(&self, _: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        Err(Error::Other("unused".into()))
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(Error::Other("unused".into()))
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Err(Error::Other("unused".into()))
    }
}

fn bar(t: i64) -> Candle {
    Candle {
        time: t,
        open: 100.0,
        high: 101.0,
        low: 99.0,
        close: 100.5,
        volume: 3.0,
    }
}

fn market(symbol: &str) -> Market {
    Market {
        id: Market::make_id(VenueId::Pacifica, symbol),
        venue: VenueId::Pacifica,
        kind: MarketKind::Perp,
        symbol: symbol.into(),
        name: format!("{symbol}-PERP"),
        decimals: 1,
        tick: 0.1,
        lot: Some(0.001),
        min_size: Some(0.001),
        max_leverage: Some(50),
        event_id: None,
        isolated_only: false,
        min_notional_usd: None,
        costs: Some(Costs {
            taker_fee: 0.0004,
            maker_fee: 0.00015,
            maint_margin: 0.01,
        }),
        address: None,
        pool: None,
        image: None,
        coin_id: None,
        dex: None,
    }
}

fn spec(symbols: &[&str]) -> RunSpec {
    RunSpec {
        strategy: "test".into(),
        markets: symbols.iter().map(|s| format!("pacifica:{s}")).collect(),
        interval: "1h".into(),
        from: FROM,
        to: FROM + 9 * H,
        capital: 1000.0,
        slippage_bps: 2.0,
    }
}

/// A fresh data dir with the fake python installed.
fn sandbox_dir() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "desk-bt-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let python = dir.join("python3");
    std::fs::write(&python, FAKE_PYTHON).unwrap();
    let mut perms = std::fs::metadata(&python).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&python, perms).unwrap();
    dir
}

struct Harness {
    dir: PathBuf,
    bt: Backtester,
    venue: FakeVenue,
    events: Mutex<Vec<BacktestEvent>>,
}

impl Harness {
    fn new(behaviour: &str, timeout: Duration) -> Self {
        let dir = sandbox_dir();
        let bt = Backtester {
            store: Store::new(&dir),
            runtime: Runtime {
                python: dir.join("python3"),
                sandbox: false,
                timeout,
            },
        };
        bt.store
            .write_strategy("test", &format!("# {behaviour}\n"))
            .unwrap();
        Self {
            dir,
            bt,
            venue: FakeVenue {
                limited: AtomicU32::new(0),
            },
            events: Mutex::default(),
        }
    }

    async fn run(&self, spec: &RunSpec, cancel: watch::Receiver<bool>) -> RunSummary {
        let feeds: Vec<Feed> = spec
            .markets
            .iter()
            .map(|id| Feed {
                venue: &self.venue,
                market: market(id.split(':').nth(1).unwrap()),
            })
            .collect();
        let on = |e: BacktestEvent| self.events.lock().unwrap().push(e);
        let id = new_run_id(1_765_000_000_000);
        let job = Job {
            id: &id,
            spec,
            feeds: &feeds,
            cancel,
            on: &on,
        };
        self.bt.execute(job).await
    }

    fn logs(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                BacktestEvent::Log { line } => Some(line.clone()),
                _ => None,
            })
            .collect()
    }
}

fn no_cancel() -> watch::Receiver<bool> {
    watch::channel(false).1
}

#[tokio::test]
async fn run_writes_data_streams_progress_and_keeps_only_results() {
    let h = Harness::new("ok", Duration::from_secs(10));
    let s = h.run(&spec(&["BTC", "ETH"]), no_cancel()).await;

    assert_eq!(s.status, RunStatus::Done, "{s:?}");
    assert_eq!(s.stats.as_ref().unwrap().net_pnl, 12.5);
    assert_eq!(s.created_at, 1_765_000_000_000);
    assert_eq!(
        h.logs(),
        [
            "files: pacifica-BTC.csv pacifica-BTC.funding.csv pacifica-ETH.csv pacifica-ETH.funding.csv ",
            &format!("first: {FROM},100,101,99,100.5,3"),
            &format!("funding: {},0.0001", FROM * 1000),
            "spec: 2",
        ]
    );
    let events = h.events.lock().unwrap().clone();
    assert!(events.contains(&BacktestEvent::Running { progress: 0.5 }));
    assert!(events.contains(&BacktestEvent::Fetching {
        market: "pacifica:ETH".into(),
        done: 2,
        total: 2
    }));
    assert!(matches!(events.last(), Some(BacktestEvent::Done { summary }) if **summary == s));

    let run_dir = h.bt.store.run_dir(&s.id);
    assert!(
        run_dir.join("data").exists(),
        "newest run keeps its market data"
    );
    let bars = data::read_candles(&run_dir, "pacifica:BTC").unwrap();
    assert_eq!(
        (bars[0].time, bars[0].close, bars[0].volume),
        (FROM, 100.5, 3.0)
    );
    assert_eq!(data::read_candles(&run_dir, "pacifica:SOL"), None);
    let tables = h.bt.store.tables(&s.id).unwrap();
    let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"pacifica:BTC candles"), "{names:?}");
    assert!(names.contains(&"pacifica:ETH funding"), "{names:?}");
    let candles = tables
        .iter()
        .find(|t| t.name == "pacifica:BTC candles")
        .unwrap();
    let text = h.bt.store.table_text(&s.id, &candles.file).unwrap();
    assert!(text.csv.starts_with("time,open,high,low,close,volume\n") && !text.truncated);
    assert_eq!(text.csv.lines().count() as u64, candles.rows + 1);
    assert_eq!(h.bt.store.result(&s.id).unwrap().trades.len(), 1);
    assert_eq!(h.bt.store.runs(), [s]);
}

#[tokio::test]
async fn strategy_error_and_crash_are_reported() {
    let h = Harness::new("error", Duration::from_secs(10));
    let s = h.run(&spec(&["BTC"]), no_cancel()).await;
    assert_eq!(s.status, RunStatus::Failed);
    assert_eq!(s.error.as_ref().unwrap().line, Some(7));

    let h = Harness::new("crash", Duration::from_secs(10));
    let e = h.run(&spec(&["BTC"]), no_cancel()).await.error.unwrap();
    assert!(e.message.contains("exited"), "{e:?}");
    assert_eq!(e.trace.trim(), "Segmentation fault in numpy");
}

#[tokio::test]
async fn timeout_kills_the_whole_process_group() {
    // Long enough for the script to start its child and write child.pid, even under load.
    let h = Harness::new("hang", Duration::from_secs(5));
    let t = Instant::now();
    let s = h.run(&spec(&["BTC"]), no_cancel()).await;
    assert_eq!(s.status, RunStatus::TimedOut);
    assert!(t.elapsed() < Duration::from_secs(15));
    let pid: i32 = std::fs::read_to_string(h.bt.store.run_dir(&s.id).join("child.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!alive(pid), "the strategy's own child process is gone too");
}

#[tokio::test]
async fn cancel_stops_the_run() {
    let h = Harness::new("hang", Duration::from_secs(30));
    let (tx, rx) = watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.send(true).unwrap();
    });
    let t = Instant::now();
    assert_eq!(
        h.run(&spec(&["BTC"]), rx).await.status,
        RunStatus::Cancelled
    );
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn sandbox_blocks_network() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let connected = |sandbox: bool| {
        let mut h = Harness::new(&format!("net {port}"), Duration::from_secs(10));
        h.bt.runtime.sandbox = sandbox;
        let listener = &listener;
        async move {
            assert_eq!(
                h.run(&spec(&["BTC"]), no_cancel()).await.status,
                RunStatus::Done
            );
            listener.accept().is_ok()
        }
    };
    assert!(
        connected(false).await,
        "control: reachable without the sandbox"
    );
    assert!(!connected(true).await, "sandboxed strategy can't connect");
}

#[tokio::test(start_paused = true)]
async fn rate_limits_wait_and_bad_input_fails_before_spawning() {
    let h = Harness::new("ok", Duration::from_secs(10));
    h.venue.limited.store(2, Ordering::SeqCst);
    let dir = h.dir.join("prep");
    let s = spec(&["BTC"]);
    let feeds = [Feed {
        venue: &h.venue,
        market: market("BTC"),
    }];
    let on = |e: BacktestEvent| h.events.lock().unwrap().push(e);
    let job = |spec| Job {
        id: "x",
        spec,
        feeds: &feeds,
        cancel: no_cancel(),
        on: &on,
    };
    data::prepare(&dir, &job(&s), "# ok").await.unwrap();
    let waits = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| **e == BacktestEvent::Waiting { retry_ms: 1_000 })
        .count();
    assert_eq!(waits, 2, "clamped to the 1 s minimum");

    let empty = spec(&["EMPTY"]);
    let feeds = [Feed {
        venue: &h.venue,
        market: market("EMPTY"),
    }];
    let job = Job {
        id: "y",
        spec: &empty,
        feeds: &feeds,
        cancel: no_cancel(),
        on: &on,
    };
    let e = data::prepare(&dir, &job, "").await.unwrap_err();
    assert_eq!(e.message, "pacifica:EMPTY: no candles in this range");
}

#[test]
fn cohort_event_serializes() {
    let event = BacktestEvent::Cohort { done: 1, total: 3 };
    let want = serde_json::json!({"type": "cohort", "done": 1, "total": 3});
    assert_eq!(serde_json::to_value(&event).unwrap(), want);
    assert_eq!(
        serde_json::from_value::<BacktestEvent>(want).unwrap(),
        event
    );
    let done = serde_json::to_value(BacktestEvent::CohortDone {
        summary: Box::new(cohort::summarize("c", 2, 1, &[])),
    })
    .unwrap();
    assert_eq!(done["type"], "cohortDone");
    assert_eq!(done["summary"]["estCredits"], 2);
}

#[test]
fn validate_rejects_bad_specs() {
    let ok = spec(&["BTC"]);
    assert_eq!(data::validate(&ok), Ok(()));
    let bad = |f: fn(&mut RunSpec)| {
        let mut s = ok.clone();
        f(&mut s);
        data::validate(&s).is_err()
    };
    assert!(bad(|s| s.interval = "7m".into()));
    assert!(bad(|s| s.markets.clear()));
    assert!(bad(|s| s.markets = vec!["pacifica:BTC".into(); 9]));
    assert!(bad(|s| s.to = s.from));
    assert!(bad(|s| s.to = s.from + 700_000 * H));
    assert!(bad(|s| s.capital = 0.0));
    assert!(bad(|s| s.capital = f64::NAN));
    assert!(bad(|s| s.slippage_bps = -1.0));
    assert!(bad(|s| s.slippage_bps = 501.0));
}

#[test]
fn store_guards_names_and_keeps_newest_runs() {
    let dir = sandbox_dir();
    let store = Store::new(&dir);
    store.seed(&[("starter", "# s")]).unwrap();
    store.delete_strategy("starter").unwrap();
    store.seed(&[("starter", "# s")]).unwrap();
    assert!(store.strategies().is_empty(), "seeded once only");
    store.write_strategy("sma_cross-2", "x").unwrap();
    assert_eq!(store.strategies(), ["sma_cross-2"]);
    for bad in ["", "../x", "a/b", "a.b", &"x".repeat(65)] {
        assert!(store.write_strategy(bad, "x").is_err(), "{bad:?}");
    }
    assert!(store.result("../strategies").is_err());
    store.delete_strategy("sma_cross-2").unwrap();
    assert!(store.strategies().is_empty());

    let s = spec(&["BTC"]);
    let ids: Vec<String> = (0..KEEP_RUNS + 3)
        .map(|i| new_run_id(1_000 + i as i64))
        .collect();
    for id in &ids {
        store.finish(id, &s, Exit::Cancelled);
    }
    let kept: Vec<String> = store.runs().into_iter().map(|r| r.id).collect();
    assert_eq!(kept.len(), KEEP_RUNS);
    assert_eq!(kept[0], *ids.last().unwrap(), "newest first");
    assert!(!kept.contains(&ids[2]), "oldest dropped");
}

#[test]
fn tables_list_names_guard_paths_and_old_runs_lose_data() {
    let dir = sandbox_dir();
    let store = Store::new(&dir);
    let s = spec(&["BTC"]);
    let ids: Vec<String> = (0..KEEP_DATA_RUNS + 2)
        .map(|i| new_run_id(5_000 + i as i64))
        .collect();
    for id in &ids {
        let run = store.run_dir(id);
        for (f, body) in [
            ("data/pacifica-BTC.csv", "time,close\n1,2\n3,4\n"),
            ("data/pacifica-BTC.funding.csv", "time,rate\n"),
            ("output/trades.csv", "side\nlong\n"),
            ("tables/my_sig.csv", "a\n1\n"),
        ] {
            std::fs::create_dir_all(run.join(f).parent().unwrap()).unwrap();
            std::fs::write(run.join(f), body).unwrap();
        }
        store.finish(id, &s, Exit::Cancelled);
    }
    let newest = ids.last().unwrap();
    let t = store.tables(newest).unwrap();
    let got: Vec<(&str, BtTableGroup, u64)> = t
        .iter()
        .map(|t| (t.name.as_str(), t.group, t.rows))
        .collect();
    assert_eq!(
        got,
        [
            ("Trades", BtTableGroup::Run, 1),
            ("my_sig", BtTableGroup::Strategy, 1),
            ("pacifica:BTC candles", BtTableGroup::Input, 2),
            ("pacifica:BTC funding", BtTableGroup::Input, 0),
        ]
    );
    let oldest = store.tables(&ids[0]).unwrap();
    assert!(
        oldest.iter().all(|t| t.group != BtTableGroup::Input),
        "old run's market data pruned"
    );
    assert!(
        oldest.iter().any(|t| t.name == "Trades"),
        "but its results stay"
    );

    for bad in [
        "../summary.json",
        "output/../../x.csv",
        "spec.json",
        "data/.x.csv",
        "strategy.py",
        "other/a.csv",
    ] {
        assert!(store.table_path(newest, bad).is_err(), "{bad:?}");
    }
    assert!(store.table_path("../x", "output/trades.csv").is_err());
    assert!(
        store.table_path(&ids[0], "data/pacifica-BTC.csv").is_err(),
        "pruned file"
    );
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks the pid exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// The bundled Python with a second market: its helper processes must work inside the sandbox.
#[tokio::test]
async fn real_runtime_signals_with_a_second_market() {
    let python = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../client/src-tauri/resources/python/bin/python3");
    if !python.exists() {
        return eprintln!("skipped: the Python runtime isn't built");
    }
    let bars: Vec<Candle> = (0..60)
        .map(|i| {
            let px = 100.0 + i as f64;
            Candle {
                open: px,
                high: px,
                low: px,
                close: px,
                ..bar(FROM + i * H)
            }
        })
        .collect();
    let (btc, eth) = (market("BTC"), market("ETH"));
    let history = |market| signal::History {
        market,
        bars: &bars,
        funding: &[],
    };
    let work = sandbox_dir().join("work");
    let secret = work.parent().unwrap().join("wallet.vault");
    std::fs::write(&secret, "key").unwrap();
    let decide = async |body: &str| {
        let code = format!(
            "\"\"\"\n@pyne\n\"\"\"\nfrom pynecore.lib import script, strategy, close, request\n\
             @script.strategy(\"t\", default_qty_type=strategy.fixed, default_qty_value=2)\n\
             def main():\n    {body}\n"
        );
        signal::decide(&signal::Decide {
            python: &python,
            work: &work,
            private: &[work.parent().unwrap().to_path_buf()],
            timeout: Duration::from_secs(60),
            spec: &spec(&["BTC", "ETH"]),
            code: &code,
            histories: &[history(&btc), history(&eth)],
            live_from: FROM + 50 * H,
        })
        .await
    };
    let s = decide(
        "strategy.entry(\"S\", strategy.short) if request.security(\"PACIFICA:ETH\", \"60\", close) > 155 else None",
    )
    .await;
    assert_eq!(s.map(|s| (s.bar, s.target)), Ok((FROM + 59 * H, -2.0)));

    let open = format!("open({:?})", secret.display().to_string());
    let e = decide(&open).await.unwrap_err();
    assert!(
        e.contains("PermissionError"),
        "wallet file is unreadable: {e}"
    );
    let e = decide("import socket; socket.create_connection((\"127.0.0.1\", 9), 1)")
        .await
        .unwrap_err();
    assert!(e.contains("PermissionError"), "no network: {e}");
}
