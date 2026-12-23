//! What spot orders and copy trading share: the swaps Desk makes with nobody at the window, and the
//! rules every one of them has to pass.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use desk_model::{Decimal, Error, Result, SpotQuote, SpotQuoteRequest};
use desk_signer::TouchIdMode;

use crate::app::App;
use crate::dto::{PriorityFee, SentOrder, SwapCheck};
use crate::spot;

/// Ok, or why not in words for the user.
pub(crate) type Check<T> = std::result::Result<T, String>;

/// One token's price from Jupiter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Px {
    pub usd: f64,
    pub liquidity: f64,
    /// Slot of the trade it comes from.
    pub slot: u64,
}

/// `now`: the newest slot in the answer (SOL is always asked for, and trades in every block).
#[derive(Debug, Clone, Default)]
pub(crate) struct Prices {
    pub of: HashMap<String, Px>,
    pub now: u64,
}

/// Below this one trader can push the price, so nothing automatic acts on it.
pub(crate) const MIN_LIQUIDITY_USD: f64 = 10_000.0;
/// About 15 minutes of slots without a trade: the price is a memory, not a market.
const MAX_AGE_SLOTS: u64 = 2_250;

impl Prices {
    /// The price, or why it can't be trusted.
    pub fn trusted(&self, mint: &str) -> Check<Px> {
        let Some(px) = self.of.get(mint).filter(|p| p.usd > 0.0) else {
            return Err("no price for it right now".into());
        };
        if px.liquidity.is_nan() || px.liquidity < MIN_LIQUIDITY_USD {
            return Err(format!(
                "its pools hold only ${:.0}, under ${MIN_LIQUIDITY_USD:.0} the price is easy to push",
                px.liquidity
            ));
        }
        if self.now.saturating_sub(px.slot) > MAX_AGE_SLOTS {
            return Err("its price is old, nobody traded it for 15 minutes".into());
        }
        Ok(*px)
    }
}

impl Prices {
    pub fn sol(&self) -> Check<f64> {
        let px = self.of.get(spot::WSOL).map(|p| p.usd);
        (px.filter(|p| *p > 0.0)).ok_or_else(|| "no SOL price right now".into())
    }
}

/// How far a quote may be from the price feed on top of the slippage.
const QUOTE_GAP: f64 = 0.02;

/// USD per token the quote really gives, after every fee in the route.
pub(crate) fn effective(q: &SpotQuote, is_buy: bool) -> f64 {
    match is_buy {
        true => q.in_usd / q.out_amount,
        false => q.out_usd / q.in_amount,
    }
}

/// A quote that disagrees with the feed means one of the two is wrong or the pool is too thin.
pub(crate) fn check_quote(q: &SpotQuote, is_buy: bool, px: f64, slippage_bps: u32) -> Check<()> {
    let gap = effective(q, is_buy) / px - 1.0;
    let max = f64::from(slippage_bps) / 10_000.0 + QUOTE_GAP;
    if gap.abs() <= max {
        return Ok(());
    }
    Err(format!(
        "the swap would be {:.1}% off the price",
        gap.abs() * 100.0
    ))
}

/// The outside world, so tests can stand in for it.
#[async_trait]
pub(crate) trait World: Send + Sync {
    async fn prices(&self, mints: &[String]) -> Result<Prices>;
    async fn quote(&self, req: SpotQuoteRequest) -> Result<SpotQuote>;
    /// What the wallet can sell of it.
    async fn held(&self, mint: &str) -> Result<Decimal>;
    async fn swap(&self, quote_id: &str, fee: PriorityFee) -> Result<SentOrder>;
    /// Why nothing may be signed now. `opens`: it buys.
    fn blocked(&self, opens: bool) -> Option<String>;
    fn tell(&self, text: String);
}

#[async_trait]
impl World for Arc<App> {
    async fn prices(&self, mints: &[String]) -> Result<Prices> {
        spot::prices(mints).await
    }
    async fn quote(&self, req: SpotQuoteRequest) -> Result<SpotQuote> {
        spot::quote(req).await
    }
    async fn held(&self, mint: &str) -> Result<Decimal> {
        let b = spot::balance(self, mint).await?;
        Ok(b.amount.parse().unwrap_or_default())
    }
    async fn swap(&self, quote_id: &str, fee: PriorityFee) -> Result<SentOrder> {
        spot::auto_swap(self, quote_id, fee).await
    }
    fn blocked(&self, opens: bool) -> Option<String> {
        blocked(self, opens)
    }
    fn tell(&self, text: String) {
        self.notice(text);
    }
}

/// An error in words for the user, without its code.
pub(crate) fn reason(e: &Error) -> String {
    match e {
        Error::Rejected { message, .. } => message.clone(),
        e => e.to_string(),
    }
}

/// Nothing automatic unlocks Desk, asks for Touch ID or goes around the daily loss limit.
pub(crate) fn blocked(app: &App, opens: bool) -> Option<String> {
    if app.keys().mode() == TouchIdMode::EveryTrade {
        return Some("Desk is set to ask on every trade, so it can't act by itself".into());
    }
    if !app.session_status().unlocked {
        return Some("Desk is locked".into());
    }
    match opens {
        true => app.check_open().err().map(|e| reason(&e)),
        false => None,
    }
}

impl App {
    /// An automatic swap whose outcome was looked up on the chain.
    pub(crate) fn auto_resolved(&self, c: &SwapCheck) {
        let fill =
            (c.result.as_ref()).and_then(|r| Some((r.result.filled_size, r.result.avg_price?)));
        let dir = self.wallet_dir();
        let id = &c.quote.quote_id;
        let order = (self.spot_orders).resolved(&dir, id, c.outcome, fill);
        let copy = self.copier.resolved(&dir, id, c.outcome, fill);
        order.into_iter().chain(copy).for_each(|t| self.notice(t));
    }

    /// Panic: copy trading goes off, spot orders but stop-losses are cancelled. Returns what is
    /// already on its way.
    pub(crate) fn auto_stop_all(&self) -> Vec<String> {
        let dir = self.wallet_dir();
        let mut sent = self.copier.stop_all(&dir);
        sent.extend(self.spot_orders.cancel_all(&dir));
        sent
    }

    /// Follows and spot orders that need Desk open, for the question when quitting.
    pub(crate) fn auto_running(&self) -> usize {
        let dir = self.wallet_dir();
        self.copier.running(&dir) + self.spot_orders.waiting(&dir)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use desk_model::{OrderResult, OrderStatus};

    use super::*;

    pub const USDC: &str = desk_jup_predict::USDC_MINT;

    pub fn fee() -> PriorityFee {
        PriorityFee {
            level: crate::dto::PriorityLevel::Off,
            max_lamports: 0,
        }
    }

    /// A market that does what the test says. Quotes cost nothing unless `quote_gap` is set.
    #[derive(Default)]
    pub struct Fake {
        pub px: Mutex<HashMap<String, Px>>,
        pub quote_gap: Mutex<f64>,
        pub held: Mutex<Decimal>,
        pub blocked: Mutex<Option<String>>,
        /// Answers of the next swaps; empty: filled.
        pub answers: Mutex<Vec<Error>>,
        pub quoted: Mutex<Vec<SpotQuoteRequest>>,
        pub swapped: Mutex<Vec<SpotQuote>>,
        pub told: Mutex<Vec<String>>,
        /// Runs just before a swap is sent.
        #[allow(clippy::type_complexity)]
        pub on_swap: Mutex<Option<Box<dyn Fn() + Send>>>,
        quotes: Mutex<HashMap<String, SpotQuote>>,
    }

    impl Fake {
        pub fn at(mint: &str, usd: f64) -> Self {
            let f = Self::default();
            f.set(mint, usd);
            f
        }
        pub fn set(&self, mint: &str, usd: f64) {
            let px = Px {
                usd,
                liquidity: 1e6,
                slot: 10_000,
            };
            self.px.lock().unwrap().insert(mint.into(), px);
        }
        pub fn swaps(&self) -> usize {
            self.swapped.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl World for Fake {
        async fn prices(&self, _: &[String]) -> Result<Prices> {
            Ok(Prices {
                of: self.px.lock().unwrap().clone(),
                now: 10_000,
            })
        }
        async fn quote(&self, req: SpotQuoteRequest) -> Result<SpotQuote> {
            let px = self.px.lock().unwrap()[&req.mint].usd;
            let gap = 1.0 + *self.quote_gap.lock().unwrap();
            let is_buy = req.side == desk_model::OrderSide::Buy;
            let n = |d: &Decimal| d.to_string().parse::<f64>().unwrap();
            let (in_mint, out_mint, in_amount, out_amount) = if is_buy {
                let (desk_model::Size::Usd(v) | desk_model::Size::Base(v)) = &req.size;
                let usd = req.spend.as_ref().map_or(n(v), n);
                (USDC.into(), req.mint.clone(), usd, usd / (px * gap))
            } else {
                let (desk_model::Size::Usd(v) | desk_model::Size::Base(v)) = &req.size;
                (req.mint.clone(), USDC.into(), n(v), n(v) * px * gap)
            };
            let mut quotes = self.quotes.lock().unwrap();
            let q = SpotQuote {
                in_mint,
                out_mint,
                in_amount,
                out_amount,
                in_usd: if is_buy { in_amount } else { in_amount * px },
                out_usd: if is_buy { out_amount * px } else { out_amount },
                ref_px: px,
                cost_usd: 0.0,
                price_impact_pct: String::new(),
                route_label: String::new(),
                quote_id: format!("q{}", quotes.len()),
                expires_at: i64::MAX,
            };
            quotes.insert(q.quote_id.clone(), q.clone());
            self.quoted.lock().unwrap().push(req);
            Ok(q)
        }
        async fn held(&self, _: &str) -> Result<Decimal> {
            Ok(*self.held.lock().unwrap())
        }
        async fn swap(&self, quote_id: &str, _: PriorityFee) -> Result<SentOrder> {
            if let Some(f) = &*self.on_swap.lock().unwrap() {
                f();
            }
            let q = self.quotes.lock().unwrap()[quote_id].clone();
            self.swapped.lock().unwrap().push(q.clone());
            if let Some(e) = self.answers.lock().unwrap().pop() {
                return Err(e);
            }
            let is_buy = q.in_mint == USDC;
            let filled_size = if is_buy { q.out_amount } else { q.in_amount };
            Ok(SentOrder {
                result: OrderResult {
                    client_id: q.quote_id.clone(),
                    venue_order_id: None,
                    status: OrderStatus::Filled,
                    filled_size,
                    avg_price: Some(effective(&q, is_buy)),
                    tx_signature: Some("sig".into()),
                    message: None,
                },
                latency_ms: None,
                fee_usd: None,
            })
        }
        fn blocked(&self, _: bool) -> Option<String> {
            self.blocked.lock().unwrap().clone()
        }
        fn tell(&self, text: String) {
            self.told.lock().unwrap().push(text);
        }
    }

    #[test]
    fn thin_stale_and_missing_prices_are_not_trusted() {
        let px = |liquidity, slot| Px {
            usd: 1.0,
            liquidity,
            slot,
        };
        let of = [
            ("good", px(10_000.0, 10_000)),
            ("thin", px(9_999.0, 10_000)),
            ("nan", px(f64::NAN, 10_000)),
            ("old", px(1e6, 10_000 - MAX_AGE_SLOTS - 1)),
        ];
        let p = Prices {
            of: of.map(|(k, v)| (k.to_owned(), v)).into(),
            now: 10_000,
        };
        assert!(p.trusted("good").is_ok());
        for bad in ["thin", "nan", "old", "missing"] {
            assert!(p.trusted(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_quote_far_from_the_feed_is_refused() {
        let f = Fake::at("T", 2.0);
        let req = SpotQuoteRequest {
            mint: "T".into(),
            side: desk_model::OrderSide::Buy,
            size: desk_model::Size::Usd(10.into()),
            slippage_bps: 50,
            money: Default::default(),
            spend: None,
        };
        let q = f.quote(req).await.unwrap();
        assert!(check_quote(&q, true, 2.0, 50).is_ok());
        assert!(check_quote(&q, true, 1.96, 50).is_ok(), "2% + slippage");
        assert!(check_quote(&q, true, 1.9, 50).is_err());
        assert!(check_quote(&q, true, 2.2, 50).is_err());
    }

    #[tokio::test]
    async fn nothing_automatic_signs_while_locked_or_asking_every_time() {
        let (app, _dir) = crate::tests::trading_app(vec![]).await;
        assert_eq!(blocked(&app, true), None);
        app.lock();
        assert!(blocked(&app, false).unwrap().contains("locked"));
        app.session_unlock(None).await.unwrap();
        app.keys().set_mode(TouchIdMode::EveryTrade).unwrap();
        assert!(blocked(&app, false).unwrap().contains("every trade"));
    }
}
