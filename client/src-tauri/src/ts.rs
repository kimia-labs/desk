//! Generates `client/src/gen/index.ts` from desk-model + dto types (ts-rs).
//!
//! Regenerate: `UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types`
//! (from `main/`). Without `UPDATE_TS` the test fails when the file is stale.

use std::path::PathBuf;

use desk_backtest::{
    BacktestEvent, BacktestResult, BtError, BtPoint, BtStats, BtTable, BtTableGroup, BtTableText,
    BtTrade, RunSpec, RunStatus, RunSummary,
};
use desk_engine::algo::{
    AlgoKind, AlgoSpec, AlgoState, AlgoStatus, Curve, Fallback, Resting, Schedule, Shape, TwapSlice,
};
use desk_engine::pair::{PairLeg, PairLegSpec, PairSpec, PairState, PairStatus};
use desk_model::*;
use desk_wire::{CandleUpdate, ErrorKind, Merged, StatusUpdate, TradesUpdate};
use ts_rs::{Config, TS};

use crate::dto::*;

const HEADER: &str = "// GENERATED from crates/model + client/src-tauri/src/dto.rs. Do not edit.\n\
// Regenerate (from main/): UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types\n";

fn generate() -> String {
    // i64 timestamps are unix ms/s: safe as JS numbers.
    let cfg = Config::new().with_large_int("number");
    let mut out = String::from(HEADER);
    macro_rules! decl {
        ($($t:ty),* $(,)?) => {$(
            out.push_str("\nexport ");
            out.push_str(&<$t>::decl(&cfg));
            out.push('\n');
        )*};
    }
    decl!(
        // desk-model
        VenueId,
        VenueStatus,
        MarketKind,
        Side,
        Position,
        OpenOrderType,
        OpenOrder,
        Fill,
        VenueAccount,
        Desk,
        Market,
        Costs,
        Ticker,
        Level,
        Book,
        Candle,
        FundingRate,
        Trade,
        PredictionOutcome,
        PredictionEvent,
        PredictionQuote,
        NewsItem,
        CalendarKind,
        CalendarEvent,
        OrderSide,
        TimeInForce,
        OrderKind,
        Size,
        TpSl,
        OrderRequest,
        OrderStatus,
        OrderResult,
        // desk-engine algos
        Schedule,
        TwapSlice,
        Fallback,
        Shape,
        Curve,
        AlgoKind,
        AlgoSpec,
        AlgoStatus,
        Resting,
        AlgoState,
        // desk-backtest
        RunSpec,
        BacktestEvent,
        RunStatus,
        RunSummary,
        BtStats,
        BtTrade,
        BtPoint,
        BacktestResult,
        BtError,
        BtTableGroup,
        BtTable,
        BtTableText,
        // desk-engine pairs
        PairLegSpec,
        PairSpec,
        PairStatus,
        PairLeg,
        PairState,
        // app
        OrderOutcome,
        ErrorKind,
        ErrorDto,
        WalletKind,
        WalletStorage,
        WalletStatus,
        WalletCreated,
        WalletBalances,
        VenueEquity,
        EquityPoint,
        SecurityMode,
        SessionStatus,
        Merged,
        BookVenue,
        Sub,
        StreamEvent,
        BookUpdate,
        CandleUpdate,
        TradesUpdate,
        StatusUpdate,
    );
    out
}

#[test]
fn ts_types_fresh() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/gen/index.ts");
    let want = generate();
    // Optional fields render as `?`, matching serde's skip_serializing_if.
    assert!(want.contains("liqPx?: number"), "{want}");
    assert!(want.contains("retryAfterMs?: number"), "{want}");
    assert!(want.contains("updatedAt: number"), "{want}");
    if std::env::var_os("UPDATE_TS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "client/src/gen/index.ts is stale. Run (from main/): UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types"
    );
}
