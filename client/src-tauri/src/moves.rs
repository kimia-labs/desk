//! Moving a resting order: the venue's own one-step edit where it keeps the order's terms, else
//! cancel and then re-place. There are never two orders resting, and an unknown answer ends it.

use std::time::Duration;

use desk_model::{Decimal, Error, OnBook, OrderRequest, Pubkey, Result, Size, Venue, VenueId};

use crate::app::App;
use crate::dto::MoveOutcome;
use crate::dto::SentOrder;
use crate::guard::opens;
use crate::order_log::{OrderAction, describe};
use crate::timing::TimedSigner;

/// A cancelled order can take a moment to show up as ended.
const READ_TRIES: u32 = 5;
const READ_EVERY: Duration = Duration::from_millis(300);

/// `size` less what filled since it was typed. None = nothing is left to move.
fn less_filled(size: Decimal, was_left: Decimal, left: Decimal) -> Option<Decimal> {
    let size = size - (was_left - left).max(Decimal::ZERO);
    (size > Decimal::ZERO).then(|| size.normalize())
}

fn not_open() -> Error {
    Error::Rejected {
        code: "order_gone".into(),
        message: "it has filled, or isn't open any more".into(),
    }
}

/// How the order ended, once the venue shows it.
async fn ended(v: &dyn Venue, owner: &Pubkey, symbol: &str, id: &str) -> Option<OnBook> {
    for i in 0..READ_TRIES {
        if i > 0 {
            tokio::time::sleep(READ_EVERY).await;
        }
        if let Ok(Some(o)) = v.on_book(owner, symbol, id).await
            && !o.is_open
        {
            return Some(o);
        }
    }
    None
}

impl App {
    /// `was_left`: the unfilled size the trader saw. What filled since comes off `req`'s size.
    /// `Err`: the old order is as it was, or for "unknown" may be either. `Ok`: the old one is gone.
    pub async fn move_order(
        &self,
        venue: VenueId,
        order_id: &str,
        was_left: Decimal,
        req: &OrderRequest,
    ) -> Result<MoveOutcome> {
        let what = format!("order {order_id} to {}", describe(req));
        let mut line = self.log_start(venue, OrderAction::Move, Some(&req.symbol), what);
        line.named(&req.client_id);
        let moved = self.swap_order(venue, order_id, was_left, req).await;
        match &moved {
            Ok(Ok(sent)) => line.sent(&Ok(sent.clone())),
            Ok(Err(Error::Unknown(m))) => {
                line.refused(&Error::Unknown(format!("the old order is gone. {m}")));
            }
            Ok(Err(e)) => line.refused(&Error::Other(format!("the old order is gone. {e}"))),
            Err(e) => line.refused(e),
        }
        moved.map(MoveOutcome::from)
    }

    /// `move_order`; the inner error: the old order is gone and there is no new one.
    async fn swap_order(
        &self,
        venue: VenueId,
        order_id: &str,
        was_left: Decimal,
        req: &OrderRequest,
    ) -> Result<Result<SentOrder>> {
        if opens(req) {
            self.check_open()?;
        }
        let Size::Base(asked) = req.size else {
            return Err(Error::Other("a moved order needs a size in coins".into()));
        };
        let is_algos = (self.algo_list().iter())
            .flat_map(|a| a.resting.iter().chain(&a.ladder))
            .any(|r| r.venue_order_id == order_id);
        if is_algos {
            return Err(Error::Rejected {
                code: "algo_order".into(),
                message: "an algo placed this order and follows it. Cancel the algo instead".into(),
            });
        }
        let v = self.venue(venue)?;
        let owner = self.owner()?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        let timed = TimedSigner::new(&s);
        let now = v.on_book(&owner, &req.symbol, order_id).await?;
        let now = now.filter(|o| o.is_open).ok_or_else(not_open)?;
        let size = less_filled(asked, was_left, now.left).ok_or_else(not_open)?;
        let mut req = OrderRequest {
            size: Size::Base(size),
            ..req.clone()
        };

        let sent = match v.move_order(order_id, &req, &timed).await {
            Ok(Some(r)) => Ok(r),
            Err(e @ Error::Unknown(_)) => return Err(e),
            // refused: some venues drop the old order all the same
            Err(e) => match v.on_book(&owner, &req.symbol, order_id).await {
                Ok(Some(o)) if o.is_open => return Err(e),
                Ok(_) => Err(e),
                Err(_) => {
                    return Err(Error::Unknown(format!(
                        "refused ({e}), and the old order couldn't be checked"
                    )));
                }
            },
            Ok(None) => {
                v.cancel_order(&req.symbol, order_id, &timed).await?;
                // a reduce-only order can't grow the position, however much of the old one filled
                let left = match req.reduce_only {
                    true => Some(size),
                    false => (ended(v.as_ref(), &owner, &req.symbol, order_id).await)
                        .map(|o| less_filled(size, now.left, o.left).unwrap_or_default()),
                };
                match left {
                    Some(left) if left > Decimal::ZERO => {
                        req.size = Size::Base(left);
                        v.place_order(&req, &timed).await
                    }
                    Some(_) => Err(not_open()),
                    None => Err(Error::Other(
                        "couldn't read how much of it had filled, so nothing new was placed".into(),
                    )),
                }
            }
        };
        if let Ok(r) = &sent {
            self.note_terms(venue, &req, r);
        }
        Ok(sent.map(|r| timed.sent(r)))
    }
}
