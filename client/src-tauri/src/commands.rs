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
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use zeroize::Zeroizing;

use desk_backtest::{
    BacktestEvent, BacktestResult, BtTable, BtTableText, CohortSpec, RunSpec, RunSummary,
};

use crate::app::{App, batched_sink};
use crate::backtests::{self, Backtests};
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

#[tauri::command]
pub async fn spot_quote(app: S<'_>, req: SpotQuoteRequest) -> R<SpotQuote> {
    Ok(crate::spot::quote(&app, req).await?)
}

/// Swaps a quote from `spot_quote` (single use, expires).
#[tauri::command]
pub async fn spot_swap(app: S<'_>, quote_id: String) -> R<OrderResult> {
    Ok(crate::spot::swap(&app, &quote_id).await?)
}

#[tauri::command]
pub async fn lp_positions(app: S<'_>) -> R<Vec<LpPosition>> {
    Ok(crate::lp::positions(&app).await?)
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
