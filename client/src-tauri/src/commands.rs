//! Tauri commands: thin wrappers over `App`. JS args are camelCase (`venueOrderId`).

use std::sync::Arc;

use desk_engine::algo::{AlgoSpec, AlgoState};
use desk_engine::pair::{PairSpec, PairState};
use desk_model::{
    Book, CalendarEvent, Candle, Decimal, Desk, Fill, FundingRate, LpPosition, Market, NewsItem,
    OrderRequest, OrderResult, OrderSide, PredictionEvent, PredictionQuote, Side, Size, SpotQuote,
    SpotQuoteRequest, Ticker, TpSl, VenueAccount, VenueId,
};
use desk_news::News;
use tauri::ipc::{Channel, CommandArg, CommandItem, InvokeBody, InvokeError, InvokeResponseBody};
use tauri::{Manager, State};
use zeroize::Zeroizing;

use desk_backtest::{
    BacktestEvent, BacktestResult, BtTable, BtTableText, CohortSpec, RunSpec, RunSummary,
};

use crate::app::{App, batched_sink};
use crate::backtests::{self, Backtests};
use crate::clipboard;
use crate::dto::{
    EquityPoint, ErrorDto, HyperliquidCheck, LossLimit, MoveOutcome, OptionIv, OrderOutcome,
    PriorityFee, SecurityMode, SentOrder, SessionStatus, Sub, SwapCheck, TelegramStatus,
    TokenBalance, UpdateStatus, VenueFlows, VenueHistory, VenueTransfers, WalletBalances,
    WalletCreated, WalletStatus, WalletToken,
};
use crate::order_log::{OrderFrom, OrderLogEntry, sent_from};
use crate::send::SendPreview;
use crate::strategies::{Strategies, StrategyRun, live::StrategyLimits};
use crate::telegram::Telegram;
use crate::transfers::OwnMove;

pub(crate) type S<'a> = State<'a, Arc<App>>;
/// `S` for everything that signs or changes a venue link. The UI sends the wallet it shows with
/// every call (`wallet`, see data/tauri.ts); if that isn't the one in use the command never runs,
/// and while it runs the wallet can't change.
pub struct Shown<'a> {
    app: S<'a>,
    _held: tokio::sync::OwnedRwLockReadGuard<()>,
}

impl std::ops::Deref for Shown<'_> {
    type Target = App;
    fn deref(&self) -> &App {
        &self.app
    }
}

impl<'r, 'de: 'r, Rt: tauri::Runtime> CommandArg<'de, Rt> for Shown<'r> {
    fn from_command(command: CommandItem<'de, Rt>) -> Result<Self, InvokeError> {
        let name = command.name;
        let args = match command.message.payload() {
            InvokeBody::Json(v) => v,
            InvokeBody::Raw(_) => &serde_json::Value::Null,
        };
        let shown = args["wallet"].as_str();
        let app = S::from_command(command)?;
        let held = app.hold_shown(shown).map_err(|e| {
            app.order_log.turned_down(shown, name, args, &e);
            InvokeError::from(serde_json::json!(ErrorDto::from(e)))
        })?;
        Ok(Self { app, _held: held })
    }
}

pub(crate) type R<T> = Result<T, ErrorDto>;
type Strats<'a> = State<'a, Arc<Strategies>>;

/// Messages are JSON arrays of `StreamEvent`, batched every `app::BATCH_EVERY`.
#[tauri::command]
pub fn stream_open(app: S<'_>, window: tauri::WebviewWindow, channel: Channel<InvokeResponseBody>) {
    let (sink, pump) = batched_sink(move |json| {
        if let Err(err) = channel.send(InvokeResponseBody::Json(json)) {
            tracing::debug!(error = %err, "stream send failed");
        }
    });
    app.stream_open(window.label(), sink);
    tauri::async_runtime::spawn(pump);
}

#[tauri::command]
pub fn stream_set(app: S<'_>, window: tauri::WebviewWindow, subs: Vec<Sub>) {
    app.stream_set(window.label(), subs);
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
pub async fn implied_vol(coin: String) -> R<Vec<OptionIv>> {
    Ok(crate::options::implied_vol(&coin).await?)
}

#[tauri::command]
pub async fn account(app: S<'_>, venue: VenueId) -> R<VenueAccount> {
    Ok(app.account(venue).await?)
}

#[tauri::command]
pub async fn trade_history(app: S<'_>) -> R<Vec<VenueHistory>> {
    Ok(app.trade_history().await?)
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
pub async fn venue_flows(app: S<'_>, since: i64) -> R<Vec<VenueFlows>> {
    Ok(app.flows(since).await?)
}

#[tauri::command]
pub async fn place_order(
    app: Shown<'_>,
    venue: VenueId,
    req: OrderRequest,
    from: Option<OrderFrom>,
) -> R<SentOrder> {
    Ok(sent_from(from, app.place_order(venue, &req)).await?)
}

/// Every order, cancel and stop Desk sent, newest first, from every wallet on this Mac.
#[tauri::command]
pub async fn own_transfers(app: S<'_>) -> R<Vec<OwnMove>> {
    Ok(app.own_transfers().await?)
}

/// `mint` none: SOL. `amount`: exact decimal string. Signs nothing.
#[tauri::command]
pub async fn send_prepare(
    app: S<'_>,
    to: String,
    mint: Option<String>,
    amount: Decimal,
) -> R<SendPreview> {
    Ok(app.send_prepare(&to, mint.as_deref(), amount).await?)
}

/// Touch ID, or `password`, for the one send `id`; good for 60 s.
#[tauri::command]
pub async fn send_approve(app: Shown<'_>, id: String, password: Option<String>) -> R<()> {
    Ok(app.send_approve(&id, password.map(Zeroizing::new)).await?)
}

/// Sends once. "unknown" is never retried: `own_transfers` settles it.
#[tauri::command]
pub async fn send_funds(app: Shown<'_>, id: String) -> R<String> {
    Ok(app.send_funds(&id).await?)
}

#[tauri::command]
pub async fn venue_transfers(app: S<'_>) -> R<Vec<VenueTransfers>> {
    Ok(app.venue_transfers().await?)
}

#[tauri::command]
pub async fn order_log(app: S<'_>) -> R<Vec<OrderLogEntry>> {
    Ok(app.order_log().await?)
}

/// Scale orders: one result per request, in order. Reconcile `unknown` errors by client id.
#[tauri::command]
pub async fn place_orders(
    app: Shown<'_>,
    venue: VenueId,
    reqs: Vec<OrderRequest>,
    from: Option<OrderFrom>,
) -> R<Vec<OrderOutcome>> {
    let results = sent_from(from, app.place_orders(venue, &reqs)).await?;
    Ok(results.into_iter().map(OrderOutcome::from).collect())
}

/// Progress streams as `algo` events.
#[tauri::command]
pub async fn algo_start(app: Shown<'_>, spec: AlgoSpec) -> R<AlgoState> {
    Ok(app.algo_start(spec).await?)
}

#[tauri::command]
pub fn algo_pause(app: S<'_>, id: String) -> R<()> {
    Ok(app.algo_pause(&id)?)
}

/// Paused or restored algos only; signs like a new start.
#[tauri::command]
pub async fn algo_resume(app: Shown<'_>, id: String) -> R<AlgoState> {
    Ok(app.algo_resume(&id).await?)
}

#[tauri::command]
pub fn algo_cancel(app: S<'_>, id: String) -> R<()> {
    Ok(app.algo_cancel(&id)?)
}

/// Panic: ends every algo but trailing stops and waits for orders on their way. Returns what is
/// still out.
#[tauri::command]
pub async fn algo_stop_all(app: S<'_>) -> R<Vec<String>> {
    Ok(app.algo_stop_all().await)
}

/// Things the user must know that no command returned; each once. A "notice" event says when.
#[tauri::command]
pub fn notices_take(app: S<'_>) -> Vec<String> {
    app.take_notices()
}

#[tauri::command]
pub fn algo_list(app: S<'_>) -> Vec<AlgoState> {
    app.algo_list()
}

/// Funding-arb pair: checks both venues, sends both legs at once. Progress streams as `pair`.
#[tauri::command]
pub async fn pair_open(app: Shown<'_>, spec: PairSpec) -> R<PairState> {
    Ok(app.pair_open(spec).await?)
}

/// Both legs reduce-only; Open or Unhedged pairs.
#[tauri::command]
pub async fn pair_close(app: Shown<'_>, id: String) -> R<PairState> {
    Ok(app.pair_close(&id).await?)
}

/// Every pair, newest first (closed and failed ones too).
#[tauri::command]
pub fn pairs(app: S<'_>) -> Vec<PairState> {
    app.pairs()
}

#[tauri::command]
pub async fn cancel_order(
    app: Shown<'_>,
    venue: VenueId,
    symbol: String,
    venue_order_id: String,
    from: Option<OrderFrom>,
) -> R<()> {
    let cancel = app.cancel_order(venue, &symbol, &venue_order_id);
    Ok(sent_from(from, cancel).await?)
}

/// `size_left`: the unfilled size on screen. Rejects while the old order stands (or "unknown").
#[tauri::command]
pub async fn move_order(
    app: Shown<'_>,
    venue: VenueId,
    venue_order_id: String,
    size_left: Decimal,
    req: OrderRequest,
    from: Option<OrderFrom>,
) -> R<MoveOutcome> {
    let moved = app.move_order(venue, &venue_order_id, size_left, &req);
    Ok(sent_from(from, moved).await?)
}

#[tauri::command]
pub async fn set_position_tpsl(
    app: Shown<'_>,
    venue: VenueId,
    symbol: String,
    side: Side,
    take_profit: Option<TpSl>,
    stop_loss: Option<TpSl>,
    from: Option<OrderFrom>,
) -> R<()> {
    let (tp, sl) = (take_profit.as_ref(), stop_loss.as_ref());
    let set = app.set_position_tpsl(venue, &symbol, side, tp, sl);
    Ok(sent_from(from, set).await?)
}

/// The account's leverage on this market; null where the venue has no such setting.
#[tauri::command]
pub async fn leverage(app: S<'_>, venue: VenueId, symbol: String) -> R<Option<u32>> {
    Ok(app.leverage(venue, &symbol).await?)
}

#[tauri::command]
pub async fn cancel_all(
    app: Shown<'_>,
    venue: VenueId,
    symbol: Option<String>,
    from: Option<OrderFrom>,
) -> R<u32> {
    Ok(sent_from(from, app.cancel_all(venue, symbol.as_deref())).await?)
}

#[tauri::command]
pub async fn order_status(
    app: Shown<'_>,
    venue: VenueId,
    client_id: String,
) -> R<Option<OrderResult>> {
    Ok(app.order_status(venue, &client_id).await?)
}

#[tauri::command]
pub async fn wallet_status(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_status_fresh().await?)
}

/// Reconnects a stored wallet, else makes one (12 words returned once). `password` sets the
/// encrypted file's password on first use, else must match it. `name` (here and in import and
/// watch): add another wallet and use it.
#[tauri::command]
pub async fn wallet_create(
    app: S<'_>,
    runs: Strats<'_>,
    password: String,
    touch_id: bool,
    name: Option<String>,
) -> R<WalletCreated> {
    runs.check_none_live()?;
    Ok(app
        .wallet_create(Zeroizing::new(password), touch_id, name)
        .await?)
}

/// `secret`: 12/24-word phrase or base58 private key (64-byte keypair or 32-byte seed).
#[tauri::command]
pub async fn wallet_import(
    app: S<'_>,
    runs: Strats<'_>,
    secret: String,
    password: String,
    touch_id: bool,
    name: Option<String>,
) -> R<WalletStatus> {
    runs.check_none_live()?;
    let (secret, password) = (Zeroizing::new(secret), Zeroizing::new(password));
    Ok(app.wallet_import(secret, password, touch_id, name).await?)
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
pub async fn wallet_migrate(
    app: S<'_>,
    runs: Strats<'_>,
    password: String,
    touch_id: bool,
) -> R<WalletStatus> {
    runs.check_none_live()?;
    Ok(app
        .wallet_migrate(Zeroizing::new(password), touch_id)
        .await?)
}

#[tauri::command]
pub async fn wallet_watch(
    app: S<'_>,
    runs: Strats<'_>,
    pubkey: String,
    name: Option<String>,
) -> R<WalletStatus> {
    runs.check_none_live()?;
    Ok(app.wallet_watch(pubkey, name).await?)
}

/// Copies the secret key to the clipboard for a minute; the page never gets it. `password` None =
/// Touch ID.
#[tauri::command]
pub async fn wallet_export(app: Shown<'_>, password: Option<String>) -> R<()> {
    let secret = app.wallet_export(password.map(Zeroizing::new)).await?;
    let copied = clipboard::copy_secret(secret.expose())?;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(clipboard::CLEAR_AFTER).await;
        clipboard::clear(copied);
    });
    Ok(())
}

/// Keeps the key in the Keychain; `wallet_create` reconnects it.
#[tauri::command]
pub async fn wallet_disconnect(app: S<'_>, runs: Strats<'_>) -> R<WalletStatus> {
    runs.check_none_live()?;
    Ok(app.wallet_disconnect().await?)
}

/// Deletes the shown wallet's keys for good. The UI must confirm (and offer Export) first.
#[tauri::command]
pub async fn wallet_delete(
    app: S<'_>,
    runs: Strats<'_>,
    password: Option<String>,
    wallet: Option<String>,
) -> R<WalletStatus> {
    runs.check_none_live()?;
    let password = password.map(Zeroizing::new);
    Ok(app.wallet_delete(password, wallet.as_deref()).await?)
}

/// `pause`: pause this wallet's running algos and live strategies first, else they refuse the switch
/// (code "algos_running").
#[tauri::command]
pub async fn wallet_switch(
    app: S<'_>,
    runs: Strats<'_>,
    id: String,
    pause: bool,
) -> R<WalletStatus> {
    if pause {
        runs.pause_live("another wallet is in use");
    }
    runs.check_none_live()?;
    Ok(app.wallet_switch(id, pause).await?)
}

#[tauri::command]
pub async fn wallet_rename(app: S<'_>, id: String, name: String) -> R<WalletStatus> {
    Ok(app.wallet_rename(&id, &name).await?)
}

/// The user proved they wrote the new wallet's phrase down, or exported its key.
#[tauri::command]
pub async fn wallet_phrase_confirmed(app: S<'_>) -> R<WalletStatus> {
    Ok(app.wallet_phrase_confirmed().await?)
}

#[tauri::command]
pub fn security_get(app: S<'_>) -> SecurityMode {
    app.security_get()
}

#[tauri::command]
pub async fn security_set(app: S<'_>, mode: SecurityMode) -> R<SecurityMode> {
    app.rest_dead_man().await; // it wipes the keys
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

/// Call right before sending several orders for one click in every-trade mode: one approval for
/// exactly these orders, each good for one send (60 s).
#[tauri::command]
pub async fn session_confirm_orders(
    app: Shown<'_>,
    orders: Vec<(VenueId, OrderRequest)>,
    password: Option<String>,
) -> R<()> {
    let password = password.map(Zeroizing::new);
    Ok(app.session_confirm_orders(password, &orders).await?)
}

#[tauri::command]
pub async fn session_lock(app: S<'_>) -> R<()> {
    app.lock_safely().await;
    Ok(())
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
pub async fn phoenix_register(app: Shown<'_>) -> R<String> {
    Ok(app.phoenix_register().await?)
}

/// `asset` = "USDC" | "SOL"; `amount` is a decimal string. Returns the tx signature.
#[tauri::command]
pub async fn phoenix_deposit(app: Shown<'_>, asset: String, amount: Decimal) -> R<String> {
    Ok(app.phoenix_funds(true, &asset, amount).await?)
}

#[tauri::command]
pub async fn phoenix_withdraw(app: Shown<'_>, asset: String, amount: Decimal) -> R<String> {
    Ok(app.phoenix_funds(false, &asset, amount).await?)
}

#[tauri::command]
pub async fn pacifica_bind_agent(app: Shown<'_>) -> R<WalletStatus> {
    Ok(app.pacifica_bind_agent().await?)
}

/// Makes the API wallet key here; the status carries only its address (`hyperliquidPending`).
#[tauri::command]
pub async fn hyperliquid_start(app: Shown<'_>) -> R<WalletStatus> {
    Ok(app.hyperliquid_start().await?)
}

/// Links the waiting API wallet once it is approved. `accept_account`: the user agreed to trade
/// this account although another one was linked before.
#[tauri::command]
pub async fn hyperliquid_check(
    app: Shown<'_>,
    accept_account: Option<String>,
) -> R<HyperliquidCheck> {
    Ok(app.hyperliquid_check(accept_account.as_deref()).await?)
}

/// `secret`: a Hyperliquid API wallet's private key.
#[tauri::command]
pub async fn hyperliquid_link(app: Shown<'_>, secret: String) -> R<WalletStatus> {
    Ok(app.hyperliquid_link(secret.into()).await?)
}

#[tauri::command]
pub async fn hyperliquid_unlink(app: Shown<'_>) -> R<WalletStatus> {
    Ok(app.hyperliquid_unlink().await?)
}

#[tauri::command]
pub async fn pacifica_claim_access(app: Shown<'_>, code: String) -> R<()> {
    Ok(app.pacifica_claim_access(&code).await?)
}

/// `amount`: USDC decimal string.
#[tauri::command]
pub async fn pacifica_withdraw(app: Shown<'_>, amount: Decimal) -> R<()> {
    Ok(app.pacifica_withdraw(amount).await?)
}

/// `amount`: USDC decimal string, ≥ 10. Returns the tx signature.
#[tauri::command]
pub async fn pacifica_deposit(app: Shown<'_>, amount: Decimal) -> R<String> {
    Ok(app.pacifica_deposit(amount).await?)
}

#[tauri::command]
pub async fn jupiter_claim(app: Shown<'_>, position_pubkey: String) -> R<Option<String>> {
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

#[tauri::command]
pub async fn spot_quote(req: SpotQuoteRequest) -> R<SpotQuote> {
    Ok(crate::spot::quote(req).await?)
}

/// Swaps a quote from `spot_quote` (single use, expires), paying at most `fee.max_lamports` in
/// priority fees. `refuse_freezable`: reject buys of tokens whose issuer can freeze accounts.
#[tauri::command]
pub async fn spot_swap(
    app: Shown<'_>,
    quote_id: String,
    fee: PriorityFee,
    refuse_freezable: bool,
    from: Option<OrderFrom>,
) -> R<SentOrder> {
    let swap = crate::spot::swap(&app, &quote_id, fee, refuse_freezable);
    Ok(sent_from(from, swap).await?)
}

/// What the wallet can sell of one token.
#[tauri::command]
pub async fn spot_balance(app: S<'_>, mint: String) -> R<TokenBalance> {
    Ok(crate::spot::balance(&app, &mint).await?)
}

/// Sent swaps whose outcome wasn't journaled yet, looked up again. `recorded`: quote ids the UI
/// has dealt with; they are forgotten first.
#[tauri::command]
pub async fn spot_unconfirmed(app: S<'_>, recorded: Vec<String>) -> R<Vec<SwapCheck>> {
    Ok(crate::spot::unconfirmed(&app, &recorded).await?)
}

/// The wallet's tokens besides SOL and USDC.
#[tauri::command]
pub async fn wallet_tokens(app: S<'_>) -> R<Vec<WalletToken>> {
    Ok(crate::spot::tokens(&app).await?)
}

#[tauri::command]
pub async fn lp_positions(app: S<'_>) -> R<Vec<LpPosition>> {
    Ok(crate::lp::positions(&app).await?)
}

#[tauri::command]
pub fn loss_limit_get(app: S<'_>) -> LossLimit {
    app.loss_limit()
}

/// None removes the limit. Refused while today's limit is reached.
#[tauri::command]
pub async fn loss_limit_set(app: S<'_>, limit_usd: Option<f64>, flatten: bool) -> R<LossLimit> {
    Ok(app.set_loss_limit(limit_usd, flatten).await?)
}

// ---------- alerts ----------

/// macOS notification, plus Telegram when connected (its failure is the command's error).
#[tauri::command]
pub async fn alert_send(
    handle: tauri::AppHandle,
    telegram: State<'_, Arc<Telegram>>,
    text: String,
) -> R<()> {
    notify(&handle, &text);
    Ok(telegram.send(&text).await?)
}

fn notify(handle: &tauri::AppHandle, text: &str) {
    use tauri_plugin_notification::NotificationExt;
    let shown = handle
        .notification()
        .builder()
        .title("Desk")
        .body(text)
        .show();
    if let Err(e) = shown {
        tracing::warn!(error = %e, "notification not shown");
    }
}

/// `alert_send` from Rust: works with every window hidden.
pub fn alert(handle: &tauri::AppHandle, text: String) {
    notify(handle, &text);
    let Some(telegram) = handle.try_state::<Arc<Telegram>>() else {
        return;
    };
    let telegram = telegram.inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = telegram.send(&text).await {
            tracing::warn!(error = %e, "Telegram alert not sent");
        }
    });
}

#[tauri::command]
pub fn telegram_get(telegram: State<'_, Arc<Telegram>>) -> TelegramStatus {
    telegram.status()
}

/// Connects the bot to whoever messaged it last, and sends them a test message.
#[tauri::command]
pub async fn telegram_connect(
    telegram: State<'_, Arc<Telegram>>,
    token: String,
) -> R<TelegramStatus> {
    Ok(telegram.connect(token.trim()).await?)
}

#[tauri::command]
pub fn telegram_disconnect(telegram: State<'_, Arc<Telegram>>) -> R<TelegramStatus> {
    Ok(telegram.disconnect()?)
}

// ---------- quitting ----------

/// The user confirmed quitting: pause what runs first. Stays open when that leaves orders or
/// trades behind, and returns them, unless `force`.
#[tauri::command]
pub async fn quit(
    handle: tauri::AppHandle,
    app: S<'_>,
    runs: Strats<'_>,
    force: bool,
) -> R<Vec<String>> {
    runs.pause_live("Desk was closed");
    app.pause_algos().await;
    let mut left = app.left_behind();
    left.extend(app.end_dead_man().await);
    if force || left.is_empty() {
        crate::quitting::exit(&handle);
    }
    Ok(left)
}

/// desk-server base URL for on-device spot reads (backtests).
#[tauri::command]
pub fn set_server_url(url: String) {
    crate::server_venue::set_url(url);
}

// ---------- backtests ----------

type B<'a> = State<'a, Arc<Backtests>>;

fn store_err(message: String) -> ErrorDto {
    backtests::rejected(message).into()
}

/// Starts a run; returns its id. `channel` gets `BacktestEvent`s, ending with `done`.
#[tauri::command]
pub async fn backtest_run(
    app: S<'_>,
    bts: B<'_>,
    spec: RunSpec,
    channel: Channel<BacktestEvent>,
) -> R<String> {
    let on = move |ev| {
        if let Err(err) = channel.send(ev) {
            tracing::debug!(error = %err, "backtest event not sent");
        }
    };
    Ok(bts.start(&app, spec, on).await?)
}

/// Starts a cohort run; `channel` gets `cohort` progress, then `cohortDone`.
#[tauri::command]
pub async fn backtest_cohort(
    bts: B<'_>,
    spec: CohortSpec,
    channel: Channel<BacktestEvent>,
) -> R<String> {
    let on = move |ev| {
        if let Err(err) = channel.send(ev) {
            tracing::debug!(error = %err, "cohort event not sent");
        }
    };
    Ok(bts.cohort(spec, on).await?)
}

#[tauri::command]
pub fn backtest_cancel(bts: B<'_>, id: String) -> R<()> {
    Ok(bts.cancel(&id)?)
}

/// Past runs, newest first.
#[tauri::command]
pub fn backtest_runs(bts: B<'_>) -> Vec<RunSummary> {
    bts.store().runs()
}

#[tauri::command]
pub fn backtest_result(bts: B<'_>, id: String) -> R<BacktestResult> {
    bts.store().result(&id).map_err(store_err)
}

/// The run's CSV tables (engine output, strategy tables, market data).
#[tauri::command]
pub fn backtest_tables(bts: B<'_>, id: String) -> R<Vec<BtTable>> {
    bts.store().tables(&id).map_err(store_err)
}

/// One table's CSV text (capped; `truncated` says the spreadsheet has the rest).
#[tauri::command]
pub fn backtest_table(bts: B<'_>, id: String, file: String) -> R<BtTableText> {
    bts.store().table_text(&id, &file).map_err(store_err)
}

/// Opens a table in the default app for .csv (Numbers, Excel, …).
#[tauri::command]
pub fn backtest_table_open(bts: B<'_>, id: String, file: String) -> R<()> {
    let path = bts.store().table_path(&id, &file).map_err(store_err)?;
    tauri_plugin_opener::open_path(&path, None::<&str>)
        .map_err(|e| store_err(format!("couldn't open {file}: {e}")))
}

/// Shows the run's folder (every table as CSV) in Finder.
#[tauri::command]
pub fn backtest_reveal(bts: B<'_>, id: String) -> R<()> {
    let dir = bts.store().checked_run_dir(&id).map_err(store_err)?;
    tauri_plugin_opener::reveal_item_in_dir(&dir)
        .map_err(|e| store_err(format!("couldn't show the run folder: {e}")))
}

/// Saves a trades export and opens it in the default app for .csv (Numbers, Excel, …).
#[tauri::command]
pub fn trades_csv_open(handle: tauri::AppHandle, name: String, csv: String) -> R<()> {
    let dir = handle
        .path()
        .app_data_dir()
        .map_err(|e| store_err(format!("no app data folder: {e}")))?;
    let path = crate::exports::save(&dir, &name, &csv)
        .map_err(|e| store_err(format!("couldn't save {name}.csv: {e}")))?;
    tauri_plugin_opener::open_path(&path, None::<&str>)
        .map_err(|e| store_err(format!("couldn't open {}: {e}", path.display())))
}

#[tauri::command]
pub fn strategies(bts: B<'_>) -> Vec<String> {
    bts.store().strategies()
}

#[tauri::command]
pub fn strategy_read(bts: B<'_>, name: String) -> R<String> {
    bts.store().read_strategy(&name).map_err(store_err)
}

#[tauri::command]
pub fn strategy_write(bts: B<'_>, name: String, code: String) -> R<()> {
    bts.store().write_strategy(&name, &code).map_err(store_err)
}

#[tauri::command]
pub fn strategy_delete(bts: B<'_>, name: String) -> R<()> {
    bts.store().delete_strategy(&name).map_err(store_err)
}

/// Opens the strategy file in `app` (e.g. "Visual Studio Code"), or the default editor for .py.
#[tauri::command]
pub fn strategy_open_external(bts: B<'_>, name: String, app: Option<String>) -> R<()> {
    let path = bts.store().strategy_path(&name).map_err(store_err)?;
    tauri_plugin_opener::open_path(&path, app.as_deref())
        .map_err(|e| store_err(format!("couldn't open {}: {e}", path.display())))
}

/// `channel` gets the file's modified time (unix ms; 0 = deleted) whenever it changes on disk.
/// One watch at a time: a new watch or `strategy_unwatch` ends the previous one.
#[tauri::command]
pub fn strategy_watch(bts: B<'_>, name: String, channel: Channel<i64>) -> R<()> {
    Ok(bts.watch(&name, move |modified| channel.send(modified).is_ok())?)
}

#[tauri::command]
pub fn strategy_unwatch(bts: B<'_>) {
    bts.unwatch();
}

/// Starts (or restarts) the editor's Python language server, sandboxed. `channel` gets each LSP
/// JSON message it sends; resolves to the workspace root URI (the strategies folder).
#[tauri::command]
pub async fn lsp_start(bts: B<'_>, channel: Channel<String>) -> R<String> {
    let lsp = bts.lsp();
    lsp.start(move |msg| channel.send(msg).is_ok())
        .await
        .map_err(store_err)?;
    Ok(lsp.root_uri())
}

/// One LSP JSON message to the language server.
#[tauri::command]
pub async fn lsp_send(bts: B<'_>, message: String) -> R<()> {
    bts.lsp().send(&message).await.map_err(store_err)
}

/// Shows the Backtest window, creating it on first use.
#[tauri::command]
pub fn backtest_window_open(handle: tauri::AppHandle) -> R<()> {
    use tauri::Manager;
    if let Some(window) = handle.get_webview_window(BACKTEST_WINDOW) {
        window.unminimize().ok();
        return window.set_focus().map_err(|e| store_err(e.to_string()));
    }
    let url = tauri::WebviewUrl::App(format!("index.html?window={BACKTEST_WINDOW}").into());
    tauri::WebviewWindowBuilder::new(&handle, BACKTEST_WINDOW, url)
        .title("Backtest")
        .inner_size(1280.0, 820.0)
        .min_inner_size(900.0, 600.0)
        .theme(Some(tauri::Theme::Dark))
        .background_color(tauri::window::Color(10, 10, 10, 255))
        .build()
        .map(drop)
        .map_err(|e| store_err(format!("Backtest window: {e}")))
}

/// Window label; also the `?window=` value `main.tsx` branches on.
const BACKTEST_WINDOW: &str = "backtest";

// ---------- paper and live strategies ----------

/// Newest first.
#[tauri::command]
pub fn strategy_runs(runs: Strats<'_>) -> Vec<StrategyRun> {
    runs.list()
}

/// Paper trades a finished backtest's strategy on live candles. Never places an order.
#[tauri::command]
pub async fn strategy_paper(
    app: S<'_>,
    bts: B<'_>,
    runs: Strats<'_>,
    backtest_id: String,
) -> R<StrategyRun> {
    Ok(runs.paper(&app, &bts, &backtest_id).await?)
}

/// Real orders within `limits`, for a strategy with a paper run. Needs an unlocked session.
#[tauri::command]
pub async fn strategy_go_live(
    app: Shown<'_>,
    runs: Strats<'_>,
    paper_id: String,
    limits: StrategyLimits,
) -> R<StrategyRun> {
    Ok(runs.go_live(&app.app, &paper_id, limits).await?)
}

/// Refuses unless the wallet in use is the one that started it.
#[tauri::command]
pub async fn strategy_resume(app: S<'_>, runs: Strats<'_>, id: String) -> R<StrategyRun> {
    Ok(runs.resume(&app, &id).await?)
}

/// Its position stays open.
#[tauri::command]
pub async fn strategy_stop(runs: Strats<'_>, id: String) -> R<StrategyRun> {
    Ok(runs.stop(&id).await?)
}

/// Panic: stops every live strategy; returns how many.
#[tauri::command]
pub async fn strategy_stop_live(runs: Strats<'_>) -> R<usize> {
    Ok(runs.stop_live().await)
}

#[tauri::command]
pub async fn update_check(handle: tauri::AppHandle) -> R<UpdateStatus> {
    Ok(crate::updates::check(&handle).await?)
}

/// Only on the user's click. Restarts Desk when it worked, so it answers only on failure
/// (code "algos_running" while algos or live strategies run).
#[tauri::command]
pub async fn update_install(
    handle: tauri::AppHandle,
    app: S<'_>,
    runs: Strats<'_>,
    version: String,
) -> R<()> {
    runs.check_none_live()?;
    Ok(crate::updates::install(&handle, &app, &version).await?)
}
