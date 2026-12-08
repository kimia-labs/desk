//! Real data, real runtime: `DESK_PYTHON=<bundled python3> cargo test -p desk-backtest --test live
//! -- --ignored --nocapture` (kimia_bt must be importable by that interpreter).

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use desk_backtest::{
    BacktestEvent, Backtester, Feed, Job, RunSpec, RunStatus, Runtime, Store, store::new_run_id,
};
use desk_model::Venue;
use desk_pacifica::{Config, Pacifica};

const H: i64 = 3600;
const DAYS: i64 = 90;

#[tokio::test]
#[ignore = "network + DESK_PYTHON"]
async fn sma_template_on_90_days_of_pacifica_btc() {
    let python = PathBuf::from(std::env::var("DESK_PYTHON").expect("DESK_PYTHON"));
    let dir = std::env::temp_dir().join(format!("desk-bt-live-{}", std::process::id()));
    let bt = Backtester {
        store: Store::new(&dir),
        runtime: Runtime {
            python,
            sandbox: true,
            timeout: Duration::from_secs(300),
        },
    };
    let template = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../client/src-tauri/python/templates"
    );
    bt.store
        .write_strategy(
            "sma_cross",
            &std::fs::read_to_string(format!("{template}/sma_cross.py")).unwrap(),
        )
        .unwrap();
    let pacifica = Pacifica::new(Config::default());
    let btc = pacifica
        .markets()
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.symbol == "BTC")
        .unwrap();
    assert!(btc.costs.is_some(), "live fees: {:?}", btc.costs);
    let to = now_s() / H * H - H;
    let spec = RunSpec {
        strategy: "sma_cross".into(),
        markets: vec![btc.id.clone()],
        interval: "1h".into(),
        from: to - DAYS * 24 * H,
        to,
        capital: 10_000.0,
        slippage_bps: 2.0,
    };
    let feeds = [Feed {
        venue: &pacifica,
        market: btc,
    }];
    let events = Mutex::new(vec![]);
    let on = |e: BacktestEvent| {
        if !matches!(e, BacktestEvent::Running { .. }) {
            println!("{e:?}");
        }
        events.lock().unwrap().push(e);
    };
    let id = new_run_id(now_s() * 1000);
    let started = std::time::Instant::now();
    let summary = bt
        .execute(Job {
            id: &id,
            spec: &spec,
            feeds: &feeds,
            cancel: tokio::sync::watch::channel(false).1,
            on: &on,
        })
        .await;
    println!("took {:?}: {summary:#?}", started.elapsed());
    assert_eq!(summary.status, RunStatus::Done, "{:?}", summary.error);
    let result = bt.store.result(&id).unwrap();
    let stats = summary.stats.unwrap();
    assert!(stats.trades > 0 && stats.fees > 0.0);
    assert_ne!(stats.funding, 0.0, "funding charged");
    assert!(result.equity.len() > 2000, "~2160 hourly points");
    let _ = std::fs::remove_dir_all(dir);
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
