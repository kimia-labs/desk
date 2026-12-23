//! Live orders for a strategy: the limits checked before each one, and sending it at most once.

use std::sync::Arc;
use std::time::Duration;

use desk_engine::algo::plan::dec;
use desk_model::{
    Error, Market, OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus, Pubkey, Result,
    Side, Signer, Size, TpSl, Venue, VenueAccount,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const HOUR_MS: i64 = 3_600_000;
const RECONCILE_AFTER: Duration = Duration::from_secs(2);
/// `order_status` checks (RECONCILE_AFTER apart) before an order counts as unconfirmed.
const SETTLE_CHECKS: u32 = 5;
/// Resizing by less than this share of the position is noise, not a decision.
const MIN_RESIZE: f64 = 0.001;

/// Set by the user when going live; checked in Rust before every opening order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct StrategyLimits {
    pub max_position_usd: f64,
    pub max_daily_loss_usd: f64,
    pub max_orders_per_hour: u32,
    pub leverage: u32,
    /// A stop on the venue this far (%) from the average entry. It works with Desk closed.
    #[serde(default)]
    pub stop_loss_pct: Option<f64>,
}

impl StrategyLimits {
    pub fn check(&self, market: &Market) -> std::result::Result<(), String> {
        let positive = |x: f64| x.is_finite() && x > 0.0;
        if !positive(self.max_position_usd) || !positive(self.max_daily_loss_usd) {
            return Err("max position and max daily loss must be above 0".into());
        }
        if !(1..=60).contains(&self.max_orders_per_hour) {
            return Err("max orders per hour must be 1 to 60".into());
        }
        let most = market.max_leverage.unwrap_or(1);
        if !(1..=most).contains(&self.leverage) {
            return Err(format!("leverage must be 1 to {most} on {}", market.name));
        }
        if self
            .stop_loss_pct
            .is_some_and(|p| !(0.1..=50.0).contains(&p))
        {
            return Err("the venue stop must be 0.1% to 50% away".into());
        }
        Ok(())
    }
}

/// One order of a decision.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub side: OrderSide,
    pub size: f64,
    pub reduce_only: bool,
}

/// Orders from `now` to `target` (signed base units): a flip closes first, then opens. Sizes are
/// whole lots, rounded so the position never ends beyond the target; what the venue wouldn't
/// take is left out.
pub fn legs(now: f64, target: f64, price: f64, m: &Market) -> Vec<Leg> {
    let lot = m.lot.unwrap_or(m.tick);
    let lots = |x: f64| (x / lot + 1e-6).floor() * lot;
    let target = lots(target.abs()).copysign(target);
    let side = |d: f64| {
        if d > 0.0 {
            OrderSide::Buy
        } else {
            OrderSide::Sell
        }
    };
    let close = |size: f64| Leg {
        side: side(-now),
        size,
        reduce_only: true,
    };
    let open = |size: f64| Leg {
        side: side(target),
        size,
        reduce_only: false,
    };
    let least = lot.max(m.min_size.unwrap_or(0.0));
    let least_open = least.max(m.min_notional_usd.unwrap_or(0.0) / price);
    let enough = |l: &Leg| {
        // a full close always goes out; the rest must be a real change
        let full = l.reduce_only && l.size >= now.abs() - lot / 2.0;
        let least = if l.reduce_only { least } else { least_open };
        l.size > 0.0 && (full || (l.size >= least && l.size >= MIN_RESIZE * now.abs()))
    };
    let legs = if now != 0.0 && now * target <= 0.0 {
        vec![close(now.abs()), open(target.abs())]
    } else if target.abs() < now.abs() {
        vec![close(lots(now.abs() - target.abs()))]
    } else {
        vec![open(lots(target.abs() - now.abs()))]
    };
    legs.into_iter().filter(enough).collect()
}

/// Everything the limits look at, read just before the order.
pub struct Exposure<'a> {
    /// Position after the order, base units.
    pub after: f64,
    pub price: f64,
    pub venue_equity: f64,
    pub day_pnl: f64,
    pub order_times: &'a [i64],
    pub now_ms: i64,
}

/// Why this opening order must not go out.
pub fn over_limit(l: &StrategyLimits, x: &Exposure) -> Option<String> {
    let notional = x.after.abs() * x.price;
    let recent = (x.order_times.iter())
        .filter(|t| **t > x.now_ms - HOUR_MS)
        .count();
    if x.day_pnl <= -l.max_daily_loss_usd {
        return Some(daily_loss(l, x.day_pnl));
    }
    if recent >= l.max_orders_per_hour as usize {
        return Some(format!(
            "max {} orders per hour reached",
            l.max_orders_per_hour
        ));
    }
    // a NaN anywhere refuses
    if notional.is_nan() || l.max_position_usd.is_nan() || notional > l.max_position_usd {
        return Some(format!(
            "it wants a ${notional:.0} position, over the ${:.0} max",
            l.max_position_usd
        ));
    }
    let most = x.venue_equity * f64::from(l.leverage);
    if most.is_nan() || notional > most {
        return Some(format!(
            "a ${notional:.0} position needs more than {}x leverage",
            l.leverage
        ));
    }
    None
}

pub fn daily_loss(l: &StrategyLimits, day_pnl: f64) -> String {
    format!(
        "max daily loss of ${:.0} reached (${:.2} today)",
        l.max_daily_loss_usd, day_pnl
    )
}

/// How an order ended.
#[derive(Debug, PartialEq)]
pub enum Sent {
    /// No more fills can come.
    Done(OrderResult),
    /// The venue refused it, or it is proven that it never landed. Nothing was filled.
    Refused(String),
    /// Nobody knows. Never send another one until this is settled.
    Unconfirmed,
}

/// The only thing in a strategy run that can reach a venue account. Made by "Go live" and by
/// Resume, dropped on pause and stop.
pub struct Live {
    pub venue: Arc<dyn Venue>,
    pub signer: Arc<dyn Signer>,
    pub owner: Pubkey,
    /// The account-wide daily loss limit.
    pub check_open: Box<dyn Fn() -> Result<()> + Send + Sync>,
}

impl Live {
    /// The account and its signed position in `symbol`.
    pub async fn account(&self, symbol: &str) -> Result<(VenueAccount, f64)> {
        let a = self.venue.account(&self.owner).await?;
        let position = (a.positions.iter())
            .filter(|p| p.symbol == symbol)
            .map(|p| {
                if p.side == Side::Long {
                    p.size
                } else {
                    -p.size
                }
            })
            .sum::<f64>();
        Ok((a, position + 0.0)) // an empty sum is -0
    }

    pub async fn send(&self, symbol: &str, client_id: &str, leg: Leg, leverage: u32) -> Sent {
        let req = OrderRequest {
            client_id: client_id.to_owned(),
            symbol: symbol.to_owned(),
            side: leg.side,
            outcome: None,
            kind: OrderKind::Market { slippage_bps: None },
            size: Size::Base(dec(leg.size).normalize()),
            reduce_only: leg.reduce_only,
            leverage: (!leg.reduce_only).then_some(leverage),
            take_profit: None,
            stop_loss: None,
        };
        let sent = self.venue.place_order(&req, self.signer.as_ref()).await;
        match sent {
            Ok(r) => self.settle(client_id, Some(r)).await,
            Err(Error::Unknown(_)) => self.settle(client_id, None).await,
            Err(e) => Sent::Refused(e.to_string()),
        }
    }

    /// Asks the venue what became of `client_id` until that is final. Never sends anything.
    pub async fn settle(&self, client_id: &str, mut last: Option<OrderResult>) -> Sent {
        for _ in 0..SETTLE_CHECKS {
            if let Some(r) = last.take_if(|r| is_final(r.status)) {
                return Sent::Done(r);
            }
            tokio::time::sleep(RECONCILE_AFTER).await;
            match self.venue.order_status(&self.owner, client_id).await {
                Ok(Some(r)) => last = Some(r),
                Ok(None) if last.is_none() => return Sent::Refused("it never landed".into()),
                Ok(None) | Err(_) => {}
            }
        }
        match last.filter(|r| is_final(r.status)) {
            Some(r) => Sent::Done(r),
            None => Sent::Unconfirmed,
        }
    }

    /// A stop for the whole position, `pct` away from `entry`. Replaces the last one.
    pub async fn protect(&self, m: &Market, position: f64, entry: f64, pct: f64) -> Result<()> {
        let long = position > 0.0;
        let at = entry * (1.0 + if long { -pct } else { pct } / 100.0);
        let stop = TpSl {
            trigger_price: dec((at / m.tick).round() * m.tick)
                .round_dp(m.decimals.max(8))
                .normalize(),
            limit_price: None,
        };
        let side = if long { Side::Long } else { Side::Short };
        self.venue
            .set_position_tpsl(&m.symbol, side, None, Some(&stop), self.signer.as_ref())
            .await
    }
}

fn is_final(s: OrderStatus) -> bool {
    matches!(
        s,
        OrderStatus::Filled | OrderStatus::Cancelled | OrderStatus::Rejected
    )
}
