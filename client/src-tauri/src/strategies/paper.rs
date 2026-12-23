//! What a paper strategy is given: read-only market data and an account that exists only here.
//! `Venue` can place orders but only with a `Signer`; nothing in this module, or in a paper run,
//! holds either one: `MarketData` keeps the venue private and has no order method.

use std::sync::Arc;

use desk_model::{Book, Candle, Error, FundingRate, Level, OrderSide, Result, Venue};
use serde::{Deserialize, Serialize};

/// A venue reduced to the reads a strategy run needs.
#[derive(Clone)]
pub struct MarketData {
    venue: Arc<dyn Venue>,
    symbol: String,
}

impl MarketData {
    pub fn new(venue: Arc<dyn Venue>, symbol: &str) -> Self {
        Self {
            venue,
            symbol: symbol.to_owned(),
        }
    }

    pub async fn book(&self) -> Result<Book> {
        self.venue.book(&self.symbol).await
    }

    /// Unix s, inclusive. May include the bar still forming.
    pub async fn candles(&self, interval: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        self.venue.candles(&self.symbol, interval, from, to).await
    }

    /// Unix ms. Venues without funding history give none, as in a backtest.
    pub async fn funding(&self, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        match self.venue.funding_history(&self.symbol, from, to).await {
            Err(Error::Rejected { code, .. }) if code == "unsupported" => Ok(vec![]),
            r => r,
        }
    }
}

/// The strategy's own position and money, from its fills. Paper and live keep the same books.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    /// Signed base units: + long, - short.
    pub position: f64,
    pub avg_price: f64,
    /// Closed PnL, net of fees, funding included. USD.
    pub realized: f64,
    pub fees: f64,
    /// Positive = earned.
    pub funding: f64,
    /// Times the position went back to flat (or flipped).
    pub closed_trades: u32,
}

impl Ledger {
    pub fn equity(&self, capital: f64, price: f64) -> f64 {
        capital + self.realized + self.position * (price - self.avg_price)
    }

    /// Books one fill; returns the PnL it closed, before its fee.
    pub fn fill(&mut self, side: OrderSide, size: f64, price: f64, fee: f64, lot: f64) -> f64 {
        let signed = signed(side, size);
        let before = self.position;
        // whole lots, so float dust never looks like a position
        self.position = ((before + signed) / lot).round() * lot;
        let mut pnl = 0.0;
        if before * signed >= 0.0 {
            let total = before.abs() + size;
            self.avg_price = (self.avg_price * before.abs() + price * size) / total;
        } else {
            pnl = size.min(before.abs()) * (price - self.avg_price) * before.signum();
            if self.position == 0.0 || self.position * before < 0.0 {
                self.closed_trades += 1;
                self.avg_price = if self.position == 0.0 { 0.0 } else { price };
            }
        }
        self.realized += pnl - fee;
        self.fees += fee;
        pnl
    }

    /// One settled funding rate on the position held (+ rate: longs pay).
    pub fn fund(&mut self, rate: f64, price: f64) {
        let paid = -self.position * price * rate;
        self.realized += paid;
        self.funding += paid;
    }
}

pub fn signed(side: OrderSide, size: f64) -> f64 {
    match side {
        OrderSide::Buy => size,
        OrderSide::Sell => -size,
    }
}

/// Best bid / ask middle of a usable book.
pub fn mid(book: &Book) -> Option<f64> {
    let (bid, ask) = (book.bids.first()?.price, book.asks.first()?.price);
    (bid > 0.0 && ask >= bid && ask.is_finite()).then_some((bid + ask) / 2.0)
}

/// A simulated market order on the live book: takes the levels it would have taken, then the
/// backtest's slippage on top. `(filled, average price)`; less than `size` on a thin book.
pub fn take(book: &Book, side: OrderSide, size: f64, slippage_bps: f64) -> Option<(f64, f64)> {
    let levels: &[Level] = match side {
        OrderSide::Buy => &book.asks,
        OrderSide::Sell => &book.bids,
    };
    let (mut left, mut cost) = (size, 0.0);
    for l in levels {
        let q = left.min(l.size);
        cost += q * l.price;
        left -= q;
        if left <= 0.0 {
            break;
        }
    }
    let filled = size - left.max(0.0);
    let worse = 1.0 + signed(side, slippage_bps) / 10_000.0;
    (filled > 0.0).then(|| (filled, cost / filled * worse))
}

#[cfg(test)]
mod tests {
    use super::*;
    use OrderSide::{Buy, Sell};
    use desk_model::VenueId;

    #[test]
    fn ledger_adds_reduces_flips_and_funds() {
        let mut l = Ledger::default();
        l.fill(Buy, 1.0, 100.0, 0.1, 0.01);
        l.fill(Buy, 1.0, 110.0, 0.1, 0.01);
        assert_eq!((l.position, l.avg_price), (2.0, 105.0));
        assert_eq!(l.fill(Sell, 0.5, 115.0, 0.0, 0.01), 5.0);
        assert_eq!(l.closed_trades, 0);
        l.fund(0.001, 100.0);
        assert!((l.funding + 0.15).abs() < 1e-9, "longs pay");
        // flips: closes 1.5 at -5, opens 0.5 short at 100
        assert_eq!(l.fill(Sell, 2.0, 100.0, 0.0, 0.01), -7.5);
        assert_eq!((l.position, l.avg_price, l.closed_trades), (-0.5, 100.0, 1));
        assert!((l.equity(1000.0, 90.0) - (1000.0 + 5.0 - 7.5 - 0.2 - 0.15 + 5.0)).abs() < 1e-9);
    }

    #[test]
    fn a_paper_order_walks_the_book_then_slips() {
        let level = |price, size| Level {
            price,
            size,
            venue: VenueId::Pacifica,
        };
        let book = Book {
            bids: vec![level(99.0, 1.0)],
            asks: vec![level(100.0, 1.0), level(102.0, 1.0)],
            updated_at: 0,
        };
        assert_eq!(mid(&book), Some(99.5));
        assert_eq!(take(&book, Buy, 2.0, 0.0), Some((2.0, 101.0)));
        assert_eq!(take(&book, Sell, 5.0, 100.0), Some((1.0, 98.01)), "thin");
        assert_eq!(
            take(
                &Book {
                    bids: vec![],
                    ..book
                },
                Sell,
                1.0,
                0.0
            ),
            None
        );
    }
}
