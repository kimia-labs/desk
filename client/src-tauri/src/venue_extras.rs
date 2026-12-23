//! What only some venues offer: margin modes, TWAPs the venue works itself, scheduled cancel.

use desk_model::{Decimal, MarginMode, OrderSide, Result, Side, TwapRequest, VenueId, VenueTwap};

use crate::app::App;
use crate::commands::{R, S, Shown};
use crate::dto::{DeadManStatus, PhoenixFee};
use crate::guard::sells_spot;
use crate::order_log::OrderAction;

impl App {
    pub async fn margin_mode(&self, venue: VenueId, symbol: &str) -> Result<Option<MarginMode>> {
        let v = self.venue(venue)?;
        match self.owner() {
            Ok(owner) => v.margin_mode(&owner, symbol).await,
            Err(_) => Ok(None),
        }
    }

    pub async fn margin_mode_set(
        &self,
        venue: VenueId,
        symbol: &str,
        mode: MarginMode,
    ) -> Result<()> {
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        v.set_margin_mode(symbol, mode, &s).await
    }

    pub async fn margin_move(
        &self,
        venue: VenueId,
        symbol: &str,
        side: Side,
        usd: Decimal,
    ) -> Result<()> {
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        v.move_margin(symbol, side, usd, &s).await
    }

    pub async fn venue_twap_start(&self, venue: VenueId, req: &TwapRequest) -> Result<String> {
        let side = match req.side {
            OrderSide::Buy => "buy",
            OrderSide::Sell => "sell",
        };
        let what = format!(
            "TWAP {side} {} over {} min, run by the venue",
            req.size, req.minutes
        );
        let line = self.log_start(venue, OrderAction::Place, Some(&req.symbol), what);
        let started = self.start_venue_twap(venue, req).await;
        line.done(&started, |id| Some(format!("TWAP {id} runs")));
        started
    }

    async fn start_venue_twap(&self, venue: VenueId, req: &TwapRequest) -> Result<String> {
        if !req.reduce_only && !sells_spot(&req.symbol, req.side) {
            self.check_open()?;
        }
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        v.start_twap(req, &s).await
    }

    pub async fn venue_twap_cancel(&self, venue: VenueId, symbol: &str, id: &str) -> Result<()> {
        let what = format!("TWAP {id}");
        let line = self.log_start(venue, OrderAction::Cancel, Some(symbol), what);
        let cancelled = self.end_venue_twap(venue, symbol, id).await;
        line.cancelled(id, &cancelled);
        cancelled
    }

    async fn end_venue_twap(&self, venue: VenueId, symbol: &str, id: &str) -> Result<()> {
        let v = self.venue(venue)?;
        let s = (self.signer(self.trade_key(venue)?).await?).for_one_action();
        v.cancel_twap(symbol, id, &s).await
    }

    /// Tries every one; the first refusal is returned at the end.
    pub(crate) async fn cancel_twaps(&self, venue: VenueId, twaps: &[VenueTwap]) -> Result<()> {
        let mut result = Ok(());
        for t in twaps {
            let r = self.venue_twap_cancel(venue, &t.symbol, &t.id).await;
            result = result.and(r);
        }
        result
    }

    /// TWAPs that go on after Desk quits.
    pub(crate) fn venue_twaps(&self) -> usize {
        self.desk().venues.iter().map(|v| v.twaps.len()).sum()
    }
}

/// Null where the market or the account has no such choice.
#[tauri::command]
pub async fn margin_mode(app: S<'_>, venue: VenueId, symbol: String) -> R<Option<MarginMode>> {
    Ok(app.margin_mode(venue, &symbol).await?)
}

#[tauri::command]
pub async fn margin_mode_set(
    app: Shown<'_>,
    venue: VenueId,
    symbol: String,
    mode: MarginMode,
) -> R<()> {
    Ok(app.margin_mode_set(venue, &symbol, mode).await?)
}

/// `usd` below 0 takes margin out. Ask the user first.
#[tauri::command]
pub async fn margin_move(
    app: Shown<'_>,
    venue: VenueId,
    symbol: String,
    side: Side,
    usd: Decimal,
) -> R<()> {
    Ok(app.margin_move(venue, &symbol, side, usd).await?)
}

/// Returns the venue's id for it.
#[tauri::command]
pub async fn venue_twap_start(app: Shown<'_>, venue: VenueId, req: TwapRequest) -> R<String> {
    Ok(app.venue_twap_start(venue, &req).await?)
}

#[tauri::command]
pub async fn venue_twap_cancel(
    app: Shown<'_>,
    venue: VenueId,
    symbol: String,
    id: String,
) -> R<()> {
    Ok(app.venue_twap_cancel(venue, &symbol, &id).await?)
}

#[tauri::command]
pub fn dead_man_get(app: S<'_>) -> DeadManStatus {
    app.dead_man_status()
}

#[tauri::command]
pub async fn dead_man_set(app: Shown<'_>, minutes: Option<u32>, on_quit: bool) -> R<DeadManStatus> {
    Ok(app.dead_man_set(minutes, on_quit).await?)
}

/// The window keeps the choice and sends it at every start.
#[tauri::command]
pub fn phoenix_fee_set(app: S<'_>, level: PhoenixFee) {
    app.setup.phoenix_fee(level);
}
