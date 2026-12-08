//! Pure algo math: slicing, ladders, repricing rules, ids, randomness. No I/O, no clock.

use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

use desk_model::{Decimal, OrderSide};
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};

use super::{Curve, Quote, Shape};

const BPS: i64 = 10_000;
/// Irregular lots: each is `mean × uniform(IRREGULAR_LOW, IRREGULAR_HIGH)` (Insilico GUESS).
const IRREGULAR_LOW: f64 = 0.5;
const IRREGULAR_HIGH: f64 = 1.5;
/// Keeps the thin end of a skewed size curve from rounding to zero.
const SIZE_FLOOR: f64 = 0.05;

/// SplitMix64: tiny, seedable, good enough for jitter and lot sizes (not for keys).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn from_entropy() -> Self {
        Self(
            std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish(),
        )
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn between(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

/// Lowercase v4-shaped UUID (Pacifica requires one as client id).
pub fn uuid(hi: u64, lo: u64) -> String {
    let hi = (hi & !0xf000) | 0x4000;
    let lo = (lo & !(0b11 << 62)) | (0b10 << 62);
    let h = format!("{hi:016x}{lo:016x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Child client ids are derived from the algo id and a sequence number, so a restored algo
/// keeps producing fresh, reproducible ids.
pub fn child_id(algo_id: &str, seq: u32) -> String {
    let mut seed = algo_id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    seed ^= u64::from(seq).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut r = Rng::new(seed);
    uuid(r.next_u64(), r.next_u64())
}

pub fn dec(x: f64) -> Decimal {
    Decimal::from_f64(x).unwrap_or_default()
}

pub fn float(x: Decimal) -> f64 {
    x.to_f64().unwrap_or_default()
}

pub fn floor_to(x: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return x;
    }
    (x / step).floor() * step
}

pub fn ceil_to(x: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return x;
    }
    (x / step).ceil() * step
}

pub fn round_to(x: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return x;
    }
    (x / step).round() * step
}

/// Lot sizes for `total` over `weights.len()` lots: each floored to `lot`, the remainder on
/// the last one so the sum is exact.
pub fn split(total: Decimal, weights: &[f64], lot: Decimal) -> Vec<Decimal> {
    let Some((_, head)) = weights.split_last() else {
        return vec![];
    };
    let sum: f64 = weights.iter().sum();
    let mut out: Vec<Decimal> = head
        .iter()
        .map(|w| floor_to(total * dec(w / sum), lot))
        .collect();
    let rest: Decimal = out.iter().sum();
    out.push(total - rest);
    out
}

pub fn even_weights(n: u32) -> Vec<f64> {
    vec![1.0; n as usize]
}

pub fn irregular_weights(n: u32, rng: &mut Rng) -> Vec<f64> {
    (0..n)
        .map(|_| rng.between(IRREGULAR_LOW, IRREGULAR_HIGH))
        .collect()
}

pub fn lot_weights(n: u32, irregular: bool, rng: &mut Rng) -> Vec<f64> {
    if irregular {
        irregular_weights(n, rng)
    } else {
        even_weights(n)
    }
}

/// Next TWAP slice: an even (or randomly scaled) share of what is left, never below
/// `min_order`, never above `remaining`; the last slice takes everything.
pub fn twap_slice(
    remaining: Decimal,
    slices_left: u32,
    lot: Decimal,
    min_order: Decimal,
    scale: f64,
) -> Decimal {
    if slices_left <= 1 {
        return remaining;
    }
    let share = floor_to(remaining * dec(scale) / Decimal::from(slices_left), lot);
    share.max(min_order).min(remaining)
}

pub fn slice_scale(irregular: bool, rng: &mut Rng) -> f64 {
    if irregular {
        rng.between(IRREGULAR_LOW, IRREGULAR_HIGH)
    } else {
        1.0
    }
}

/// `interval` moved by a random ±`pct`%.
pub fn jittered(interval: Duration, pct: u8, rng: &mut Rng) -> Duration {
    let f = 1.0 + f64::from(pct) / 100.0 * rng.between(-1.0, 1.0);
    interval.mul_f64(f.max(0.0))
}

/// Chase rests on its own side of the book: bid for buys, ask for sells.
pub fn own_side(side: OrderSide, q: &Quote) -> Decimal {
    match side {
        OrderSide::Buy => q.bid,
        OrderSide::Sell => q.ask,
    }
}

/// The far side, where a marketable limit fills at once.
pub fn far_side(side: OrderSide, q: &Quote) -> Decimal {
    match side {
        OrderSide::Buy => q.ask,
        OrderSide::Sell => q.bid,
    }
}

/// Re-quote when the best price moved at least one tick from the resting price.
pub fn needs_reprice(resting: Decimal, target: Decimal, tick: Decimal) -> bool {
    (resting - target).abs() >= tick
}

/// Worst price a chase may follow to: `bps` away from the start quote, against the trader.
pub fn chase_limit(side: OrderSide, anchor: Decimal, bps: u32) -> Decimal {
    let d = anchor * Decimal::from(bps) / Decimal::from(BPS);
    match side {
        OrderSide::Buy => anchor + d,
        OrderSide::Sell => anchor - d,
    }
}

pub fn beyond_limit(side: OrderSide, target: Decimal, limit: Decimal) -> bool {
    match side {
        OrderSide::Buy => target > limit,
        OrderSide::Sell => target < limit,
    }
}

/// Where along [0, 1] the i-th of n points sits. Skew 0 bunches toward 0, skew 1 toward 1.
/// Exponential is a steeper cubic (Insilico wording; exact formula GUESS).
pub fn curve_pos(c: Curve, t: f64) -> f64 {
    let Some(k) = power(c.shape) else { return t };
    let s = c.skew.clamp(0.0, 1.0);
    (1.0 - s) * t.powi(k) + s * (1.0 - (1.0 - t).powi(k))
}

/// Relative size at point t. Linear = equal; otherwise skew 0 puts size near 0, skew 1 near 1,
/// skew 0.5 is equal.
pub fn curve_weight(c: Curve, t: f64) -> f64 {
    let Some(k) = power(c.shape) else { return 1.0 };
    let s = c.skew.clamp(0.0, 1.0);
    (SIZE_FLOOR + (1.0 - s) * (1.0 - t) + s * t).powi(k - 1)
}

fn power(shape: Shape) -> Option<i32> {
    match shape {
        Shape::Linear => None,
        Shape::Cubic => Some(3),
        Shape::Exponential => Some(5),
    }
}

fn steps(n: u32) -> impl Iterator<Item = f64> {
    (0..n).map(move |i| f64::from(i) / f64::from(n.max(2) - 1))
}

/// Scale Side ladder: `orders` prices from `offset_bps` to `offset_bps + range_bps` away from
/// `quote`, below it for buys and above for sells, rounded away from the market to `tick`.
/// t = 0 is the order nearest the quote.
pub fn ladder_prices(
    side: OrderSide,
    quote: Decimal,
    orders: u32,
    offset_bps: u32,
    range_bps: u32,
    curve: Curve,
    tick: Decimal,
) -> Vec<Decimal> {
    steps(orders)
        .map(|t| {
            let bps = f64::from(offset_bps) + f64::from(range_bps) * curve_pos(curve, t);
            let d = quote * dec(bps) / Decimal::from(BPS);
            match side {
                OrderSide::Buy => floor_to(quote - d, tick),
                OrderSide::Sell => ceil_to(quote + d, tick),
            }
        })
        .collect()
}

pub fn ladder_weights(orders: u32, curve: Curve) -> Vec<f64> {
    steps(orders).map(|t| curve_weight(curve, t)).collect()
}
