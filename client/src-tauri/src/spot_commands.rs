//! Tauri commands of the spot features: protected sending and the trader's own RPC.

use crate::commands::{R, S, Shown};
use crate::copy::{CopyConfig, CopyState};
use crate::dto::OwnRpc;
use crate::spot_limits::{SpotOrder, SpotOrderRequest};
use crate::{own_rpc, spot};

/// The Jito tip in lamports every swap pays. None: protected sending is off.
#[tauri::command]
pub fn spot_protection() -> Option<u32> {
    spot::jito::tip()
}

#[tauri::command]
pub fn spot_protection_set(app: S<'_>, tip_lamports: Option<u32>) -> R<()> {
    Ok(spot::jito::set(app.data_dir(), tip_lamports)?)
}

#[tauri::command]
pub fn rpc_get() -> OwnRpc {
    own_rpc::status()
}

/// Tests the address first; it is never sent back in full.
#[tauri::command]
pub async fn rpc_set(app: S<'_>, url: String) -> R<OwnRpc> {
    Ok(own_rpc::set(&app, &url).await?)
}

#[tauri::command]
pub fn rpc_reset(app: S<'_>) -> R<OwnRpc> {
    Ok(own_rpc::reset(&app)?)
}

/// This wallet's spot orders, newest first.
#[tauri::command]
pub fn spot_orders(app: S<'_>) -> Vec<SpotOrder> {
    app.spot_orders.list(&app.wallet_dir())
}

#[tauri::command]
pub async fn spot_order_place(
    held: Shown<'_>,
    app: S<'_>,
    order: SpotOrderRequest,
) -> R<SpotOrder> {
    let _wallet_stays = held;
    let world = app.inner().clone();
    Ok((app.spot_orders.place(&app.wallet_dir(), &world, order)).await?)
}

#[tauri::command]
pub fn spot_order_cancel(app: Shown<'_>, id: String) -> R<()> {
    Ok(app.spot_orders.cancel(&app.wallet_dir(), &id)?)
}

/// This wallet's follows and what they did.
#[tauri::command]
pub fn copy_list(app: S<'_>) -> CopyState {
    app.copier.list(&app.wallet_dir())
}

/// Follows a wallet, switched off.
#[tauri::command]
pub fn copy_add(app: Shown<'_>, config: CopyConfig) -> R<CopyState> {
    let dir = app.wallet_dir();
    app.copier.add(&dir, config)?;
    Ok(app.copier.list(&dir))
}

#[tauri::command]
pub fn copy_update(app: Shown<'_>, id: String, config: CopyConfig) -> R<CopyState> {
    let dir = app.wallet_dir();
    app.copier.update(&dir, &id, config)?;
    Ok(app.copier.list(&dir))
}

/// Refused while Desk asks on every trade: it could never copy.
#[tauri::command]
pub fn copy_set_on(app: Shown<'_>, id: String, on: bool) -> R<CopyState> {
    let dir = app.wallet_dir();
    if on && let Some(why) = crate::auto::blocked(&app, true) {
        return Err(desk_model::Error::Other(why).into());
    }
    app.copier.set_on(&dir, &id, on)?;
    Ok(app.copier.list(&dir))
}

#[tauri::command]
pub fn copy_remove(app: Shown<'_>, id: String) -> R<CopyState> {
    let dir = app.wallet_dir();
    app.copier.remove(&dir, &id)?;
    Ok(app.copier.list(&dir))
}

/// Panic: ends what trades by itself. Returns what is already on its way.
#[tauri::command]
pub fn auto_stop_all(app: S<'_>) -> Vec<String> {
    app.auto_stop_all()
}
