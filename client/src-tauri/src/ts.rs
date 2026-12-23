//! Generates `client/src/gen/index.ts` from desk-model + dto types (ts-rs).
//!
//! Regenerate: `UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types`
//! (from `main/`). Without `UPDATE_TS` the test fails when the file is stale.

use std::path::PathBuf;

use desk_backtest::{
    BacktestEvent, BacktestResult, BtError, BtPoint, BtStats, BtTable, BtTableGroup, BtTableText,
    BtTrade, CohortSpec, CohortSummary, RunSpec, RunStatus, RunSummary,
};
use desk_engine::algo::{
    AlgoKind, AlgoSpec, AlgoState, AlgoStatus, Curve, Fallback, Resting, Schedule, Shape, TwapSlice,
};
use desk_engine::pair::{PairLeg, PairLegSpec, PairSpec, PairState, PairStatus, PendingOrder};
use desk_model::*;
use desk_wire::{CandleUpdate, ErrorKind, Merged, StatusUpdate, TradesUpdate};
use ts_rs::{Config, TS};

use crate::copy::{CopyConfig, CopyEntry, CopyFollow, CopySize, CopySource, CopyState, CopyStatus};
use crate::dto::*;
use crate::exits::{PanicAsk, PanicKind, Report};
use crate::order_log::{OrderAction, OrderFrom, OrderLogEntry, OrderOutcomeKind};
use crate::send::SendPreview;
use crate::spot_limits::{SpotOrder, SpotOrderKind, SpotOrderRequest, SpotOrderStatus};
use crate::strategies::live::StrategyLimits;
use crate::strategies::{StrategyFill, StrategyMode, StrategyRun, StrategyStatus};
use crate::transfers::{MoveKind, MoveStatus, OwnMove};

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
        MarginMode,
        SpotBalance,
        MarginPool,
        VenueTwap,
        OpenOrderType,
        OpenOrder,
        OrderTerms,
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
        FundingPayment,
        TransferKind,
        Transfer,
        VenueTransfers,
        MoveKind,
        MoveStatus,
        OwnMove,
        SendPreview,
        VenueHistory,
        OrderFrom,
        OrderAction,
        OrderOutcomeKind,
        OrderLogEntry,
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
        TwapRequest,
        OrderStatus,
        OrderResult,
        MarketRef,
        // desk-model onchain
        SpotHit,
        TokenOverview,
        LaunchpadState,
        Flag,
        Top10Basis,
        TokenSafety,
        PoolType,
        PoolInfo,
        Txns,
        PoolStats,
        PoolWindow,
        LaunchKind,
        LaunchEvent,
        GraduationRow,
        PoolTrade,
        Holder,
        TokenHolders,
        HolderDistribution,
        CountPoint,
        TopTrader,
        WalletHolding,
        WalletHoldings,
        WalletPnl,
        WalletTokenPnl,
        WalletTrade,
        WalletTradesPage,
        IntervalSource,
        DerivTicker,
        DerivSnapshot,
        RefSource,
        RwaQuote,
        SectorMove,
        Insight,
        CohortPool,
        CohortPools,
        CoinRef,
        SpotMoney,
        SpotQuoteRequest,
        SpotQuote,
        LpProtocol,
        LpPosition,
        JournalEntry,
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
        CohortSpec,
        CohortSummary,
        // paper and live strategies
        StrategyMode,
        StrategyStatus,
        StrategyLimits,
        StrategyFill,
        StrategyRun,
        // desk-engine pairs
        PairLegSpec,
        PairSpec,
        PairStatus,
        PendingOrder,
        PairLeg,
        PairState,
        // app
        OrderOutcome,
        MoveOutcome,
        SentOrder,
        SwapOutcome,
        SwapCheck,
        WalletToken,
        ErrorKind,
        ErrorDto,
        WalletKind,
        WalletStorage,
        WalletStatus,
        WalletCreated,
        WalletInfo,
        UpdateInfo,
        UpdateStatus,
        HyperliquidCheck,
        WalletBalances,
        TokenBalance,
        PriorityLevel,
        PriorityFee,
        PhoenixFee,
        VenueEquity,
        VenueFlows,
        EquityPoint,
        OptionIv,
        LossLimit,
        DeadManStatus,
        PanicKind,
        Report,
        PanicAsk,
        TelegramStatus,
        OwnRpc,
        SpotOrderKind,
        SpotOrderStatus,
        SpotOrderRequest,
        SpotOrder,
        CopySource,
        CopySize,
        CopyConfig,
        CopyStatus,
        CopyEntry,
        CopyFollow,
        CopyState,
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
    assert!(want.contains("export type SpotHit"), "{want}");
    assert!(want.contains("fundingApr?: number"), "{want}");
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
