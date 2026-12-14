use async_trait::async_trait;
use tokio::sync::{mpsc, watch};

use crate::{
    Book, Candle, Error, Fill, FundingRate, Market, OrderRequest, OrderResult, PredictionEvent,
    Pubkey, Result, Signer, Ticker, Trade, VenueAccount, VenueId, VenueStatus,
};

/// What the app wants streamed. The full desired set is sent on a `watch` channel;
/// the venue diffs it against what it has and (un)subscribes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subscription {
    Ticker {
        symbol: String,
    },
    Book {
        symbol: String,
    },
    /// `interval` in Desk notation: "1m" "5m" "15m" "1h" "4h" "1d"; "1s" on spot only.
    Candles {
        symbol: String,
        interval: String,
    },
    Account {
        owner: Pubkey,
    },
    /// Public prints. Venues without a trades feed ignore it.
    Trades {
        symbol: String,
    },
}

/// Streamed updates. Book and Account are always full snapshots (never deltas) so the
/// consumer can't drift; venues that receive deltas apply them internally.
#[derive(Debug, Clone)]
pub enum Event {
    Ticker(Ticker),
    Book {
        market_id: String,
        book: Book,
    },
    Candle {
        market_id: String,
        interval: String,
        candle: Candle,
    },
    Account(VenueAccount),
    /// New prints, oldest first.
    Trades {
        market_id: String,
        trades: Vec<Trade>,
    },
    /// Connection health. Emit `Stale` when no message for the venue's heartbeat budget.
    Status {
        venue: VenueId,
        status: VenueStatus,
    },
}

fn unsupported(what: &str) -> Error {
    Error::Rejected {
        code: "unsupported".into(),
        message: format!("{what} not supported on this venue"),
    }
}

/// One implementation per venue crate. All methods are safe to call concurrently.
#[async_trait]
pub trait Venue: Send + Sync {
    fn id(&self) -> VenueId;

    async fn markets(&self) -> Result<Vec<Market>>;
    async fn tickers(&self) -> Result<Vec<Ticker>>;
    async fn book(&self, symbol: &str) -> Result<Book>;
    /// `from` / `to` unix seconds, inclusive.
    async fn candles(
        &self,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>>;
    /// Read-only, needs only the wallet address. `Error::NotOnboarded` if no account.
    async fn account(&self, owner: &Pubkey) -> Result<VenueAccount>;

    /// Prediction venues only; perps return Ok(vec![]).
    async fn events(&self) -> Result<Vec<PredictionEvent>> {
        Ok(vec![])
    }

    /// Own recent fills, newest first. Venues without a history source keep this default.
    async fn fills(&self, _owner: &Pubkey) -> Result<Vec<Fill>> {
        Err(Error::Other("fills not supported on this venue".into()))
    }

    /// Settled funding rates in `[from, to]` (unix ms), oldest first. Venues without a
    /// history source keep this default (`Rejected`, code `unsupported`).
    async fn funding_history(
        &self,
        _symbol: &str,
        _from: i64,
        _to: i64,
    ) -> Result<Vec<FundingRate>> {
        Err(Error::Rejected {
            code: "unsupported".into(),
            message: "funding history not available on this venue".into(),
        })
    }

    /// Own funding payments at or after `since` (unix ms), any order. Venues without an account
    /// funding history keep this default (`Rejected`, code `unsupported`).
    async fn funding_payments(
        &self,
        _owner: &Pubkey,
        _since: i64,
    ) -> Result<Vec<crate::FundingPayment>> {
        Err(unsupported("funding payments"))
    }

    /// Long-running: connects, follows `subs`, reconnects with backoff, pushes `Event`s.
    /// Returns when `tx` is closed or `subs` sender is dropped. Errors only if unrecoverable.
    async fn run(
        &self,
        subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()>;

    /// Rounds to tick/lot, builds, signs via `signer`, sends, and confirms.
    /// On ambiguous failure returns `Error::Unknown`; caller then calls `order_status`.
    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult>;
    /// Several orders for one click (scale orders), one result per request in order. Venues
    /// override to sign once; the default places them one by one.
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        let mut out = Vec::with_capacity(reqs.len());
        for req in reqs {
            out.push(self.place_order(req, signer).await);
        }
        out
    }
    /// Venues without cancel (Jupiter Predict) return `Error::Rejected`.
    async fn cancel_order(
        &self,
        symbol: &str,
        venue_order_id: &str,
        signer: &dyn Signer,
    ) -> Result<()>;
    /// Set (or replace) TP and/or SL on an open perp position; `position_side` is Long/Short.
    /// A `None` leg is left as is. To remove a leg, cancel its trigger row from `open_orders`.
    async fn set_position_tpsl(
        &self,
        _symbol: &str,
        _position_side: crate::Side,
        _take_profit: Option<&crate::TpSl>,
        _stop_loss: Option<&crate::TpSl>,
        _signer: &dyn Signer,
    ) -> Result<()> {
        Err(unsupported("TP/SL"))
    }
    /// Cancel every open order, on one symbol or (None) all. Returns how many were cancelled.
    async fn cancel_all(&self, _symbol: Option<&str>, _signer: &dyn Signer) -> Result<u32> {
        Err(unsupported("cancel all"))
    }
    /// Reconcile by client id after `Error::Unknown`.
    /// `Ok(None)` ONLY when it is proven the order can never execute (its signed expiry /
    /// blockhash has passed AND the venue shows no trace). While it still could land, or when
    /// the venue can't be checked, return `Err(Error::Unknown)`. Callers must never re-place an
    /// order unless they got `Ok(None)`; retries reuse the same `client_id`.
    async fn order_status(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>>;
}
