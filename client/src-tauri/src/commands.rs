//! Tauri commands: thin wrappers over `App`. JS args are camelCase (`venueOrderId`).

use std::sync::Arc;

use desk_model::{
    Book, CalendarEvent, Candle, Decimal, Desk, Fill, Market, NewsItem, OrderRequest, OrderResult,
    PredictionEvent, Side, Ticker, TpSl, VenueAccount, VenueId,
};
use desk_news::News;
use tauri::State;
use tauri::ipc::Channel;

use crate::app::App;
use crate::dto::{ErrorDto, SecurityMode, StreamEvent, Sub, WalletStatus};

type S<'a> = State<'a, Arc<App>>;
type R<T> = Result<T, ErrorDto>;

#[tauri::command]
pub fn stream_open(app: S<'_>, channel: Channel<StreamEvent>) {
    app.stream_open(Box::new(move |e| {
        if let Err(err) = channel.send(e) {
            tracing::debug!(error = %err, "stream send failed");
        }
    }));
}

#[tauri::command]
pub fn stream_set(app: S<'_>, subs: Vec<Sub>) {
    app.stream_set(subs);
}

#[tauri::command]
pub async fn markets(app: S<'_>, venue: VenueId) -> R<Vec<Market>> {
    Ok(app.markets(venue).await?)
}

#[tauri::command]
pub async fn tickers(app: S<'_>, venue: VenueId) -> R<Vec<Ticker>> {
    Ok(app.tickers(venue).await?)
}

#[tauri::command]
pub async fn events(app: S<'_>) -> R<Vec<PredictionEvent>> {
    Ok(app.events().await?)
}

#[tauri::command]
pub async fn book(app: S<'_>, venue: VenueId, symbol: String) -> R<Book> {
    Ok(app.book(venue, &symbol).await?)
}

#[tauri::command]
pub async fn candles(
    app: S<'_>,
    venue: VenueId,
    symbol: String,
    interval: String,
    from: i64,
    to: i64,
) -> R<Vec<Candle>> {
    Ok(app.candles(venue, &symbol, &interval, from, to).await?)
}

#[tauri::command]
pub fn news(news: State<'_, Arc<News>>, coin: Option<String>) -> Vec<NewsItem> {
    news.news(coin.as_deref())
}

/// `from`/`to`: unix ms.
#[tauri::command]
pub async fn calendar(
    app: S<'_>,
    news: State<'_, Arc<News>>,
    from: i64,
    to: i64,
) -> R<Vec<CalendarEvent>> {
    let predictions = app.events().await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "calendar: prediction events failed");
        vec![]
    });
    Ok(news.calendar(from, to, &predictions).await)
}

#[tauri::command]
pub async fn account(app: S<'_>, venue: VenueId) -> R<VenueAccount> {
    Ok(app.account(venue).await?)
}

#[tauri::command]
pub async fn fills(app: S<'_>, venue: VenueId) -> R<Vec<Fill>> {
    Ok(app.fills(venue).await?)
}

#[tauri::command]
pub fn desk(app: S<'_>) -> Desk {
    app.desk()
}

#[tauri::command]
pub async fn place_order(app: S<'_>, venue: VenueId, req: OrderRequest) -> R<OrderResult> {
    Ok(app.place_order(venue, &req).await?)
}

#[tauri::command]
pub async fn cancel_order(
    app: S<'_>,
    venue: VenueId,
    symbol: String,
    venue_order_id: String,
) -> R<()> {
    Ok(app.cancel_order(venue, &symbol, &venue_order_id).await?)
}

#[tauri::command]
pub async fn set_position_tpsl(
    app: S<'_>,
    venue: VenueId,
    symbol: String,
    side: Side,
    take_profit: Option<TpSl>,
    stop_loss: Option<TpSl>,
) -> R<()> {
    Ok(app
        .set_position_tpsl(
            venue,
            &symbol,
            side,
            take_profit.as_ref(),
            stop_loss.as_ref(),
        )
        .await?)
}

#[tauri::command]
pub async fn cancel_all(app: S<'_>, venue: VenueId, symbol: Option<String>) -> R<u32> {
    Ok(app.cancel_all(venue, symbol.as_deref()).await?)
}

#[tauri::command]
pub async fn order_status(app: S<'_>, venue: VenueId, client_id: String) -> R<Option<OrderResult>> {
    Ok(app.order_status(venue, &client_id).await?)
}

#[tauri::command]
pub fn wallet_status(app: S<'_>) -> WalletStatus {
    app.wallet_status()
}

#[tauri::command]
pub async fn wallet_create(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_create().await?)
}

#[tauri::command]
pub async fn wallet_import(app: S<'_>, secret: String) -> R<WalletStatus> {
    Ok(app.wallet_import(secret).await?)
}

#[tauri::command]
pub async fn wallet_watch(app: S<'_>, pubkey: String) -> R<WalletStatus> {
    Ok(app.wallet_watch(pubkey).await?)
}

#[tauri::command]
pub async fn wallet_export(app: S<'_>) -> R<String> {
    Ok(app.wallet_export().await?)
}

#[tauri::command]
pub async fn wallet_delete(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_delete().await?)
}

#[tauri::command]
pub fn security_get(app: S<'_>) -> SecurityMode {
    app.security_get()
}

#[tauri::command]
pub fn security_set(app: S<'_>, mode: SecurityMode) -> R<SecurityMode> {
    Ok(app.security_set(mode)?)
}

#[tauri::command]
pub async fn phoenix_register(app: S<'_>) -> R<String> {
    Ok(app.phoenix_register().await?)
}

/// `asset` = "USDC" | "SOL"; `amount` is a decimal string. Returns the tx signature.
#[tauri::command]
pub async fn phoenix_deposit(app: S<'_>, asset: String, amount: Decimal) -> R<String> {
    Ok(app.phoenix_funds(true, &asset, amount).await?)
}

#[tauri::command]
pub async fn phoenix_withdraw(app: S<'_>, asset: String, amount: Decimal) -> R<String> {
    Ok(app.phoenix_funds(false, &asset, amount).await?)
}

#[tauri::command]
pub async fn pacifica_bind_agent(app: S<'_>) -> R<WalletStatus> {
    Ok(app.pacifica_bind_agent().await?)
}

#[tauri::command]
pub async fn pacifica_claim_access(app: S<'_>, code: String) -> R<()> {
    Ok(app.pacifica_claim_access(&code).await?)
}

/// `amount`: USDC decimal string.
#[tauri::command]
pub async fn pacifica_withdraw(app: S<'_>, amount: Decimal) -> R<()> {
    Ok(app.pacifica_withdraw(amount).await?)
}

#[tauri::command]
pub async fn jupiter_claim(app: S<'_>, position_pubkey: String) -> R<Option<String>> {
    Ok(app.jupiter_claim(&position_pubkey).await?)
}
