//! Exact Decimal <-> ticks/lots conversion.
//!
//! Quote = USDC, 1 quote lot = 1e-6 USDC.
//! 1 base lot = 10^(-baseLotsDecimals) base units (decimals may be negative: kBONK = 100 units/lot).
//! tick in USD = tickSize × 10^baseLotsDecimals / 1e6.

use desk_model::{Decimal, Error, Result};
use rust_decimal::prelude::ToPrimitive;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Units {
    /// Quote lots per base lot per tick.
    pub tick_size: u64,
    pub base_lots_decimals: i32,
}

/// Which way to round a value that is not on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    Down,
    Up,
}

pub fn pow10(e: i32) -> Decimal {
    if e >= 0 {
        Decimal::from(10u64.pow(e as u32))
    } else {
        Decimal::new(1, (-e) as u32)
    }
}

fn round(v: Decimal, r: Round) -> Decimal {
    match r {
        Round::Down => v.floor(),
        Round::Up => v.ceil(),
    }
}

impl Units {
    /// False for units whose prices or sizes would overflow or divide by zero. Live markets use
    /// -2 to 4 decimals.
    pub fn is_usable(&self) -> bool {
        self.tick_size > 0 && (-9..=9).contains(&self.base_lots_decimals)
    }

    pub fn tick_usd(&self) -> Decimal {
        (Decimal::from(self.tick_size) * pow10(self.base_lots_decimals)
            / Decimal::from(1_000_000u32))
        .normalize()
    }

    pub fn lot(&self) -> Decimal {
        pow10(-self.base_lots_decimals).normalize()
    }

    /// Price decimals shown in the UI (decimals of one tick).
    pub fn price_decimals(&self) -> u32 {
        self.tick_usd().scale()
    }

    pub fn price_to_ticks(&self, price: Decimal, r: Round) -> Result<u64> {
        if price <= Decimal::ZERO {
            return Err(reject("bad_price", format!("price {price} must be > 0")));
        }
        let t = round(price / self.tick_usd(), r);
        t.to_u64()
            .filter(|t| *t > 0)
            .ok_or_else(|| reject("bad_price", format!("price {price} rounds to no tick")))
    }

    pub fn ticks_to_price(&self, ticks: u64) -> Decimal {
        (Decimal::from(ticks) * self.tick_usd()).normalize()
    }

    /// Sizes always round down so we never trade more than asked.
    pub fn size_to_lots(&self, size: Decimal) -> Result<u64> {
        if size <= Decimal::ZERO {
            return Err(reject("bad_size", format!("size {size} must be > 0")));
        }
        let l = (size * pow10(self.base_lots_decimals)).floor();
        l.to_u64().filter(|l| *l > 0).ok_or_else(|| {
            reject(
                "min_size",
                format!("size {size} is below 1 lot ({})", self.lot()),
            )
        })
    }

    pub fn lots_to_size(&self, lots: i128) -> Decimal {
        (Decimal::from_i128_with_scale(lots, 0) * self.lot()).normalize()
    }

    /// Float-noisy venue price (61.53999999999999) -> nearest tick.
    pub fn f64_to_ticks(&self, price: f64) -> Option<u64> {
        let tick = self.tick_usd().to_f64()?;
        let t = (price / tick).round();
        (t.is_finite() && t > 0.0).then_some(t as u64)
    }
}

pub fn reject(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

/// Integer micro-USDC (quote lots) from exact USDC. Rejects sub-micro amounts.
pub fn usdc_to_micro(usdc: Decimal) -> Result<u64> {
    let m = usdc * Decimal::from(1_000_000u32);
    if m.fract() != Decimal::ZERO || m <= Decimal::ZERO {
        return Err(reject(
            "bad_amount",
            format!("{usdc} USDC is not a positive multiple of 0.000001"),
        ));
    }
    m.to_u64()
        .ok_or_else(|| reject("bad_amount", "amount too large"))
}

/// Lamports from exact SOL.
pub fn sol_to_lamports(sol: Decimal) -> Result<u64> {
    let m = sol * Decimal::from(1_000_000_000u32);
    if m.fract() != Decimal::ZERO || m <= Decimal::ZERO {
        return Err(reject(
            "bad_amount",
            format!("{sol} SOL is not a positive multiple of 1 lamport"),
        ));
    }
    m.to_u64()
        .ok_or_else(|| reject("bad_amount", "amount too large"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }
    #[test]
    fn unusable_units_are_told_apart() {
        let u = |tick_size, base_lots_decimals| Units {
            tick_size,
            base_lots_decimals,
        };
        for bad in [u(0, 2), u(100, 10), u(100, -10), u(100, i32::MIN)] {
            assert!(!bad.is_usable(), "{bad:?}");
        }
        // the widest usable ones convert without a panic
        for ok in [u(1, -9), u(1, 9), u(u64::MAX, 9), u(u64::MAX, -9)] {
            assert!(ok.is_usable());
            let _ = ok.price_to_ticks(d("1000000"), Round::Up);
            let _ = ok.size_to_lots(d("1000000000000"));
            ok.lots_to_size(i64::MAX.into());
        }
    }

    const SOL: Units = Units {
        tick_size: 100,
        base_lots_decimals: 2,
    };
    const BTC: Units = Units {
        tick_size: 100,
        base_lots_decimals: 4,
    };
    const KBONK: Units = Units {
        tick_size: 100,
        base_lots_decimals: -2,
    };
    const EURUSD: Units = Units {
        tick_size: 1,
        base_lots_decimals: 1,
    };

    /// Fixtures from the live exchange table (research §4).
    #[test]
    fn tick_and_lot_match_live_table() {
        assert_eq!(SOL.tick_usd(), d("0.01"));
        assert_eq!(SOL.lot(), d("0.01"));
        assert_eq!(BTC.tick_usd(), d("1"));
        assert_eq!(BTC.lot(), d("0.0001"));
        assert_eq!(KBONK.tick_usd(), d("0.000001"));
        assert_eq!(KBONK.lot(), d("100"));
        assert_eq!(EURUSD.tick_usd(), d("0.00001"));
        assert_eq!(EURUSD.lot(), d("0.1"));
        assert_eq!(SOL.price_decimals(), 2);
        assert_eq!(BTC.price_decimals(), 0);
        assert_eq!(KBONK.price_decimals(), 6);
    }

    #[test]
    fn price_rounding_is_directional_and_exact() {
        assert_eq!(SOL.price_to_ticks(d("61.07"), Round::Down).unwrap(), 6107);
        assert_eq!(SOL.price_to_ticks(d("61.075"), Round::Down).unwrap(), 6107);
        assert_eq!(SOL.price_to_ticks(d("61.075"), Round::Up).unwrap(), 6108);
        assert_eq!(
            BTC.price_to_ticks(d("97000.4"), Round::Down).unwrap(),
            97000
        );
        assert_eq!(
            KBONK.price_to_ticks(d("0.012345"), Round::Up).unwrap(),
            12345
        );
        assert_eq!(
            EURUSD.price_to_ticks(d("1.16123"), Round::Down).unwrap(),
            116123
        );
        assert_eq!(SOL.ticks_to_price(6107), d("61.07"));
        assert!(SOL.price_to_ticks(d("0.001"), Round::Down).is_err());
        assert!(SOL.price_to_ticks(d("-1"), Round::Up).is_err());
    }

    #[test]
    fn size_rounds_down_and_rejects_below_one_lot() {
        assert_eq!(SOL.size_to_lots(d("1.239")).unwrap(), 123);
        assert_eq!(BTC.size_to_lots(d("0.0001")).unwrap(), 1);
        assert_eq!(KBONK.size_to_lots(d("250")).unwrap(), 2);
        assert!(KBONK.size_to_lots(d("99")).is_err());
        assert!(SOL.size_to_lots(d("0.009")).is_err());
        assert_eq!(KBONK.lots_to_size(3), d("300"));
        assert_eq!(SOL.lots_to_size(-53), d("-0.53"));
    }

    #[test]
    fn float_noise_snaps_to_tick() {
        assert_eq!(SOL.f64_to_ticks(61.53999999999999), Some(6154));
        assert_eq!(KBONK.f64_to_ticks(0.012345000001), Some(12345));
    }

    #[test]
    fn collateral_amounts_are_integer() {
        assert_eq!(usdc_to_micro(d("12.5")).unwrap(), 12_500_000);
        assert!(usdc_to_micro(d("0.0000001")).is_err());
        assert_eq!(sol_to_lamports(d("0.01")).unwrap(), 10_000_000);
    }
}
