use async_trait::async_trait;
use tokio::sync::{mpsc, watch};

use crate::{
    Book, Candle, Decimal, Error, Fill, FundingRate, MarginMode, Market, OrderRequest, OrderResult,
    PredictionEvent, Pubkey, Result, Signer, Ticker, TpSl, Trade, TwapRequest, VenueAccount,
    VenueId, VenueStatus,
};

/// An entry of an earlier run of the app that was sent with a stop-loss.
#[derive(Debug, Clone, PartialEq)]
pub struct SentStop {
    pub client_id: String,
    pub venue_order_id: Option<String>,
    pub symbol: String,
    /// None: its level is not on record.
    pub stop_loss: Option<TpSl>,
}

/// What became of the stop-loss of a `SentStop`. Texts are for the trader.
#[derive(Debug, Clone, PartialEq)]
pub enum StopCheck {
    /// It is there, or was dealt with before. Some: it was set just now.
    Set(Option<String>),
    /// Missing, and trying again won't help.
    Missing(String),
    /// Missing until something may sign.
    Locked(String),
    /// Ask again. Some: why it could not be told.
    Later(Option<String>),
}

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

/// A limit order as the venue has it now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnBook {
    pub is_open: bool,
    /// Unfilled base size; for an ended order, what was unfilled when it ended.
    pub left: Decimal,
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

    /// Every own fill at or after `since` (unix ms), paged. A row that can't be read is an error:
    /// a history with a hole must not look whole. Venues whose `fills` is only the latest page
    /// must override this.
    async fn fills_since(&self, owner: &Pubkey, since: i64) -> Result<crate::FillHistory> {
        let mut fills = self.fills(owner).await?;
        fills.retain(|f| f.at >= since);
        Ok(crate::FillHistory {
            fills,
            complete_from: since,
        })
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

    /// Own deposits, withdrawals and transfers at or after `since` (unix ms), any order.
    /// Venues that don't report them keep this default (`Rejected`, code `unsupported`).
    async fn transfers(&self, _owner: &Pubkey, _since: i64) -> Result<Vec<crate::Transfer>> {
        Err(unsupported("transfers"))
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
    /// One order as it is now, also right after it ended. `None` = no trace of it.
    /// The default only knows open ones.
    async fn on_book(
        &self,
        owner: &Pubkey,
        _symbol: &str,
        venue_order_id: &str,
    ) -> Result<Option<OnBook>> {
        let orders = self.account(owner).await?.open_orders;
        let row = orders.iter().find(|o| o.venue_order_id == venue_order_id);
        row.map(|o| {
            Ok(OnBook {
                is_open: true,
                left: Decimal::try_from(o.size).map_err(|e| Error::Decode(e.to_string()))?,
            })
        })
        .transpose()
    }
    /// Swaps a resting order for `req` in one step, so there are never two and a refusal can
    /// leave the old one. `Ok(None)`: the venue has no such step that keeps everything `req`
    /// asks for, and nothing was sent.
    async fn move_order(
        &self,
        _venue_order_id: &str,
        _req: &OrderRequest,
        _signer: &dyn Signer,
    ) -> Result<Option<OrderResult>> {
        Ok(None)
    }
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
    /// The account's leverage on this market; None where the venue has no such setting or no
    /// account is linked.
    async fn leverage(&self, _owner: &Pubkey, _symbol: &str) -> Result<Option<u32>> {
        Ok(None)
    }
    /// None where the market or the account has no such choice.
    async fn margin_mode(&self, _owner: &Pubkey, _symbol: &str) -> Result<Option<MarginMode>> {
        Ok(None)
    }
    /// The mode of the market's next position. Venues refuse it while one is open.
    async fn set_margin_mode(
        &self,
        _symbol: &str,
        _mode: MarginMode,
        _signer: &dyn Signer,
    ) -> Result<()> {
        Err(unsupported("choosing the margin mode"))
    }
    /// Moves `usd` into (negative: out of) an open isolated position's own margin. An outcome of
    /// `Error::Unknown` must never be sent again by itself.
    async fn move_margin(
        &self,
        _symbol: &str,
        _position_side: crate::Side,
        _usd: crate::Decimal,
        _signer: &dyn Signer,
    ) -> Result<()> {
        Err(unsupported("changing a position's margin"))
    }
    /// Starts a TWAP the venue works itself; returns its id.
    async fn start_twap(&self, _req: &TwapRequest, _signer: &dyn Signer) -> Result<String> {
        Err(unsupported("a venue TWAP"))
    }
    async fn cancel_twap(&self, _symbol: &str, _id: &str, _signer: &dyn Signer) -> Result<()> {
        Err(unsupported("a venue TWAP"))
    }
    /// The venue cancels ALL open orders, stop-losses included, at `at` (unix ms) unless it is
    /// moved first. None clears it.
    async fn schedule_cancel(&self, _at: Option<i64>, _signer: &dyn Signer) -> Result<()> {
        Err(unsupported("a scheduled cancel"))
    }
    /// Cancel open orders and the venue's own TWAPs, on one symbol or (None) all. Reduce-only triggers (TP/SL) stay: they
    /// guard positions. Returns how many were cancelled; `Err` when any was refused.
    async fn cancel_all(&self, _symbol: Option<&str>, _signer: &dyn Signer) -> Result<u32> {
        Err(unsupported("cancel all"))
    }
    /// Solana venues only: the RPC to use from the next request on.
    fn set_rpc(&self, _url: &str) {}
    /// True when the last account read showed fills whose own take-profit / stop-loss the venue
    /// hasn't started, or leftovers of that.
    fn has_unguarded_fills(&self) -> bool {
        false
    }
    /// Sets exits for those fills. `signer` None: nothing may sign now. Returns what the trader
    /// must be told, each thing once.
    async fn guard_fills(&self, _signer: Option<&dyn Signer>) -> Vec<String> {
        vec![]
    }
    /// Finds which of these entries ended with only a part filled, whose stop-loss is therefore
    /// missing, and sets it. By client id; an entry left out needs nothing.
    async fn restore_stops(
        &self,
        _entries: &[SentStop],
        _signer: Option<&dyn Signer>,
    ) -> Vec<(String, StopCheck)> {
        vec![]
    }
    /// Reconcile by client id after `Error::Unknown`.
    /// `Ok(None)` ONLY when it is proven the order can never execute (its signed expiry /
    /// blockhash has passed AND the venue shows no trace). While it still could land, or when
    /// the venue can't be checked, return `Err(Error::Unknown)`. Callers must never re-place an
    /// order unless they got `Ok(None)`; retries reuse the same `client_id`.
    async fn order_status(&self, owner: &Pubkey, client_id: &str) -> Result<Option<OrderResult>>;
}
