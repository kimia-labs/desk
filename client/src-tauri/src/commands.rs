//! Tauri commands: thin wrappers over `App`. JS args are camelCase (`venueOrderId`).

use std::sync::Arc;

use desk_engine::algo::{AlgoSpec, AlgoState};
use desk_engine::pair::{PairSpec, PairState};
use desk_model::{
    Book, CalendarEvent, Candle, Decimal, Desk, Fill, FundingRate, Market, NewsItem, OrderRequest,
    OrderResult, OrderSide, PredictionEvent, PredictionQuote, Side, Size, Ticker, TpSl,
    VenueAccount, VenueId,
};
use desk_news::News;
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use zeroize::Zeroizing;

use crate::app::{App, batched_sink};
use crate::dto::{
    EquityPoint, ErrorDto, OrderOutcome, SecurityMode, SessionStatus, Sub, WalletBalances,
    WalletCreated, WalletStatus,
};

type S<'a> = State<'a, Arc<App>>;
type R<T> = Result<T, ErrorDto>;

/// Messages are JSON arrays of `StreamEvent`, batched every `app::BATCH_EVERY`.
#[tauri::command]
pub fn stream_open(app: S<'_>, channel: Channel<InvokeResponseBody>) {
    let (sink, pump) = batched_sink(move |json| {
        if let Err(err) = channel.send(InvokeResponseBody::Json(json)) {
            tracing::debug!(error = %err, "stream send failed");
        }
    });
    app.stream_open(sink);
    tauri::async_runtime::spawn(pump);
}

#[tauri::command]
pub fn stream_set(app: S<'_>, subs: Vec<Sub>) {
    app.stream_set(subs);
}

/// UI Retry on a broken feed: reconnect the venue now.
#[tauri::command]
pub fn venue_restart(app: S<'_>, venue: VenueId) -> R<()> {
    Ok(app.venue_restart(venue)?)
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

/// `from` / `to` unix ms.
#[tauri::command]
pub async fn funding_history(
    app: S<'_>,
    venue: VenueId,
    symbol: String,
    from: i64,
    to: i64,
) -> R<Vec<FundingRate>> {
    Ok(app.funding_history(venue, &symbol, from, to).await?)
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

/// Unix ms range. Only covers time the app was open.
#[tauri::command]
pub fn equity_history(app: S<'_>, from: i64, to: i64) -> Vec<EquityPoint> {
    app.equity_history(from, to)
}

#[tauri::command]
pub async fn place_order(app: S<'_>, venue: VenueId, req: OrderRequest) -> R<OrderResult> {
    Ok(app.place_order(venue, &req).await?)
}

/// Scale orders: one result per request, in order. Reconcile `unknown` errors by client id.
#[tauri::command]
pub async fn place_orders(
    app: S<'_>,
    venue: VenueId,
    reqs: Vec<OrderRequest>,
) -> R<Vec<OrderOutcome>> {
    let results = app.place_orders(venue, &reqs).await?;
    Ok(results.into_iter().map(OrderOutcome::from).collect())
}

/// Progress streams as `algo` events.
#[tauri::command]
pub async fn algo_start(app: S<'_>, spec: AlgoSpec) -> R<AlgoState> {
    Ok(app.algo_start(spec).await?)
}

#[tauri::command]
pub fn algo_pause(app: S<'_>, id: String) -> R<()> {
    Ok(app.algo_pause(&id)?)
}

/// Paused or restored algos only; signs like a new start.
#[tauri::command]
pub async fn algo_resume(app: S<'_>, id: String) -> R<AlgoState> {
    Ok(app.algo_resume(&id).await?)
}

#[tauri::command]
pub fn algo_cancel(app: S<'_>, id: String) -> R<()> {
    Ok(app.algo_cancel(&id)?)
}

#[tauri::command]
pub fn algo_list(app: S<'_>) -> Vec<AlgoState> {
    app.algo_list()
}

/// Funding-arb pair: checks both venues, sends both legs at once. Progress streams as `pair`.
#[tauri::command]
pub async fn pair_open(app: S<'_>, spec: PairSpec) -> R<PairState> {
    Ok(app.pair_open(spec).await?)
}

/// Both legs reduce-only; Open or Unhedged pairs.
#[tauri::command]
pub async fn pair_close(app: S<'_>, id: String) -> R<PairState> {
    Ok(app.pair_close(&id).await?)
}

/// Every pair, newest first (closed and failed ones too).
#[tauri::command]
pub fn pairs(app: S<'_>) -> Vec<PairState> {
    app.pairs()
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
pub async fn wallet_status(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_status_fresh().await?)
}

/// Reconnects a stored wallet, else makes one (12 words returned once). `password` sets the
/// encrypted file's password on first use, else must match it.
#[tauri::command]
pub async fn wallet_create(app: S<'_>, password: String, touch_id: bool) -> R<WalletCreated> {
    Ok(app
        .wallet_create(Zeroizing::new(password), touch_id)
        .await?)
}

/// `secret`: 12/24-word phrase or base58 private key (64-byte keypair or 32-byte seed).
#[tauri::command]
pub async fn wallet_import(
    app: S<'_>,
    secret: String,
    password: String,
    touch_id: bool,
) -> R<WalletStatus> {
    let (secret, password) = (Zeroizing::new(secret), Zeroizing::new(password));
    Ok(app.wallet_import(secret, password, touch_id).await?)
}

/// SOL and USDC in the wallet itself (not at a venue).
#[tauri::command]
pub async fn wallet_balances(app: S<'_>) -> R<WalletBalances> {
    Ok(app.wallet_balances().await?)
}

#[tauri::command]
pub async fn wallet_change_password(app: S<'_>, old: String, new: String) -> R<()> {
    Ok(app
        .wallet_change_password(Zeroizing::new(old), Zeroizing::new(new))
        .await?)
}

#[tauri::command]
pub async fn wallet_set_touch_id(app: S<'_>, enabled: bool, password: String) -> R<WalletStatus> {
    Ok(app
        .wallet_set_touch_id(enabled, Zeroizing::new(password))
        .await?)
}

/// Moves a Keychain wallet into the encrypted file.
#[tauri::command]
pub async fn wallet_migrate(app: S<'_>, password: String, touch_id: bool) -> R<WalletStatus> {
    Ok(app
        .wallet_migrate(Zeroizing::new(password), touch_id)
        .await?)
}

#[tauri::command]
pub async fn wallet_watch(app: S<'_>, pubkey: String) -> R<WalletStatus> {
    Ok(app.wallet_watch(pubkey).await?)
}

/// `password` None = Touch ID.
#[tauri::command]
pub async fn wallet_export(app: S<'_>, password: Option<String>) -> R<String> {
    Ok(app.wallet_export(password.map(Zeroizing::new)).await?)
}

/// Keeps the key in the Keychain; `wallet_create` reconnects it.
#[tauri::command]
pub async fn wallet_disconnect(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_disconnect().await?)
}

/// Deletes the key for good. The UI must confirm (and offer Export) first.
#[tauri::command]
pub async fn wallet_delete(app: S<'_>, password: Option<String>) -> R<WalletStatus> {
    Ok(app.wallet_delete(password.map(Zeroizing::new)).await?)
}

#[tauri::command]
pub fn security_get(app: S<'_>) -> SecurityMode {
    app.security_get()
}

#[tauri::command]
pub fn security_set(app: S<'_>, mode: SecurityMode) -> R<SecurityMode> {
    Ok(app.security_set(mode)?)
}

/// Touch ID (`password` None) or the password, once; loads every trade key into memory.
#[tauri::command]
pub async fn session_unlock(app: S<'_>, password: Option<String>) -> R<()> {
    Ok(app.session_unlock(password.map(Zeroizing::new)).await?)
}

/// Call right before a deposit / withdraw / venue setup: approves that one signature (60 s).
#[tauri::command]
pub async fn session_confirm(app: S<'_>, password: Option<String>) -> R<()> {
    Ok(app.session_confirm(password.map(Zeroizing::new)).await?)
}

#[tauri::command]
pub fn session_lock(app: S<'_>) {
    app.lock();
}

#[tauri::command]
pub fn session_status(app: S<'_>) -> SessionStatus {
    app.session_status()
}

#[tauri::command]
pub fn session_activity(app: S<'_>) {
    app.session_activity();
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

/// `amount`: USDC decimal string, ≥ 10. Returns the tx signature.
#[tauri::command]
pub async fn pacifica_deposit(app: S<'_>, amount: Decimal) -> R<String> {
    Ok(app.pacifica_deposit(amount).await?)
}

#[tauri::command]
pub async fn jupiter_claim(app: S<'_>, position_pubkey: String) -> R<Option<String>> {
    Ok(app.jupiter_claim(&position_pubkey).await?)
}

/// Jupiter Predict order preview: contracts, average price, fees, total. Buys: `Size::Usd`
/// deposit (fees come out of it); sells: `Size::Base` contracts.
#[tauri::command]
pub async fn prediction_quote(
    app: S<'_>,
    symbol: String,
    side: OrderSide,
    outcome: Side,
    size: Size,
) -> R<PredictionQuote> {
    Ok(app.prediction_quote(&symbol, side, outcome, &size).await?)
}
