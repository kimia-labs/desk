//! Order book types, wire parsing, and the local book kept from WS snapshot + deltas.

use std::collections::BTreeMap;

use desk_model::{OrderSide, Result};
use serde::Deserialize;

use crate::http::num;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub price: f64,
    pub size: f64,
}

/// One outcome token's book. Sides are best first (the API sends best LAST).
#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub token: String,
    /// Price descending.
    pub bids: Vec<Level>,
    /// Price ascending.
    pub asks: Vec<Level>,
    /// Always set from REST; the WS sends it only in the first snapshot of a token.
    pub tick_size: Option<f64>,
    /// REST only.
    pub min_order_size: Option<f64>,
    /// Unix ms (server timestamp).
    pub ts_ms: i64,
}

impl Book {
    pub fn best_bid(&self) -> Option<Level> {
        self.bids.first().copied()
    }
    pub fn best_ask(&self) -> Option<Level> {
        self.asks.first().copied()
    }
    pub fn mid(&self) -> Option<f64> {
        Some((self.best_bid()?.price + self.best_ask()?.price) / 2.0)
    }
}

#[derive(Deserialize)]
pub(crate) struct RawLevel {
    price: String,
    size: String,
}

/// `/book`, `/books` items and WS `book` events share this shape.
#[derive(Deserialize)]
pub(crate) struct RawBook {
    pub asset_id: String,
    #[serde(default)]
    bids: Vec<RawLevel>,
    #[serde(default)]
    asks: Vec<RawLevel>,
    #[serde(default)]
    timestamp: String,
    tick_size: Option<String>,
    min_order_size: Option<String>,
}

impl RawBook {
    pub fn parse(self) -> Result<Book> {
        let levels = |raw: Vec<RawLevel>| -> Result<Vec<Level>> {
            raw.iter()
                .map(|l| {
                    Ok(Level {
                        price: num(&l.price)?,
                        size: num(&l.size)?,
                    })
                })
                .collect()
        };
        let mut bids = levels(self.bids)?;
        let mut asks = levels(self.asks)?;
        bids.sort_by(|a, b| b.price.total_cmp(&a.price));
        asks.sort_by(|a, b| a.price.total_cmp(&b.price));
        Ok(Book {
            token: self.asset_id,
            bids,
            asks,
            tick_size: self.tick_size.as_deref().map(num).transpose()?,
            min_order_size: self.min_order_size.as_deref().map(num).transpose()?,
            ts_ms: self.timestamp.parse().unwrap_or(0),
        })
    }
}

/// Price in millionths: exact map key for any Polymarket tick (0.1 .. 0.0001).
fn key(price: f64) -> i64 {
    (price * 1e6).round() as i64
}

fn price(key: i64) -> f64 {
    key as f64 / 1e6
}

/// Book kept from a snapshot plus `price_change` deltas.
pub(crate) struct LocalBook {
    token: String,
    bids: BTreeMap<i64, f64>,
    asks: BTreeMap<i64, f64>,
    tick_size: Option<f64>,
    ts_ms: i64,
}

impl LocalBook {
    pub fn new(token: String) -> Self {
        Self {
            token,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            tick_size: None,
            ts_ms: 0,
        }
    }

    /// Replaces both sides. Keeps the known tick when the snapshot has none.
    pub fn snapshot(&mut self, b: &Book) {
        let side = |ls: &[Level]| ls.iter().map(|l| (key(l.price), l.size)).collect();
        self.bids = side(&b.bids);
        self.asks = side(&b.asks);
        self.tick_size = b.tick_size.or(self.tick_size);
        self.ts_ms = b.ts_ms;
    }

    /// One level update. `Buy` = bid level. Size 0 removes the level.
    pub fn apply(&mut self, side: OrderSide, price: f64, size: f64, ts_ms: i64) {
        let book = match side {
            OrderSide::Buy => &mut self.bids,
            OrderSide::Sell => &mut self.asks,
        };
        if size > 0.0 {
            book.insert(key(price), size);
        } else {
            book.remove(&key(price));
        }
        self.ts_ms = self.ts_ms.max(ts_ms);
    }

    /// Top `n` levels per side, best first.
    pub fn top(&self, n: usize) -> Book {
        let lv = |(k, s): (&i64, &f64)| Level {
            price: price(*k),
            size: *s,
        };
        Book {
            token: self.token.clone(),
            bids: self.bids.iter().rev().take(n).map(lv).collect(),
            asks: self.asks.iter().take(n).map(lv).collect(),
            tick_size: self.tick_size,
            min_order_size: None,
            ts_ms: self.ts_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = include_str!("../tests/fixtures/book.json");

    fn lv(price: f64, size: f64) -> Level {
        Level { price, size }
    }

    #[test]
    fn parses_rest_book_best_first() {
        let b = serde_json::from_str::<RawBook>(BOOK)
            .unwrap()
            .parse()
            .unwrap();
        assert!(b.token.starts_with("1116621296"));
        assert_eq!(b.best_bid(), Some(lv(0.978, 46600.12)));
        assert_eq!(b.best_ask(), Some(lv(0.979, 52033.76)));
        assert!(b.bids.windows(2).all(|w| w[0].price > w[1].price));
        assert!(b.asks.windows(2).all(|w| w[0].price < w[1].price));
        assert_eq!(b.tick_size, Some(0.001));
        assert_eq!(b.min_order_size, Some(5.0));
        assert_eq!(b.ts_ms, 1796733040304);
        assert!((b.mid().unwrap() - 0.9785).abs() < 1e-9);
    }

    #[test]
    fn delta_replay() {
        let snap: RawBook = serde_json::from_value(serde_json::json!({
            "asset_id": "T", "timestamp": "1000", "tick_size": "0.01",
            "bids": [{"price":"0.40","size":"10"},{"price":"0.45","size":"5"}],
            "asks": [{"price":"0.55","size":"7"},{"price":"0.50","size":"3"}],
        }))
        .unwrap();
        let mut lb = LocalBook::new("T".into());
        lb.snapshot(&snap.parse().unwrap());
        let b = lb.top(50);
        assert_eq!(b.bids, vec![lv(0.45, 5.0), lv(0.40, 10.0)]);
        assert_eq!(b.asks, vec![lv(0.50, 3.0), lv(0.55, 7.0)]);

        lb.apply(OrderSide::Buy, 0.47, 2.0, 1001); // new best bid
        lb.apply(OrderSide::Sell, 0.50, 0.0, 1002); // best ask removed
        lb.apply(OrderSide::Sell, 0.55, 9.0, 1003); // size replaced
        lb.apply(OrderSide::Buy, 0.30, 0.0, 1004); // removing a missing level is a no-op
        let b = lb.top(50);
        assert_eq!(b.bids, vec![lv(0.47, 2.0), lv(0.45, 5.0), lv(0.40, 10.0)]);
        assert_eq!(b.asks, vec![lv(0.55, 9.0)]);
        assert_eq!(b.best_bid(), Some(lv(0.47, 2.0)));
        assert_eq!(b.best_ask(), Some(lv(0.55, 9.0)));
        assert!((b.mid().unwrap() - 0.51).abs() < 1e-9);
        assert_eq!(b.ts_ms, 1004);
        assert_eq!(b.tick_size, Some(0.01));
        assert_eq!(lb.top(1).bids, vec![lv(0.47, 2.0)]);

        // A later snapshot without tick_size keeps the known tick.
        let mut again = b.clone();
        again.tick_size = None;
        lb.snapshot(&again);
        assert_eq!(lb.top(50).tick_size, Some(0.01));
    }
}
