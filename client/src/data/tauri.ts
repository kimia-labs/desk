import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { BacktestEvent, PanicAsk } from "@/gen";
import type { StreamEvent } from "@/model";
import { useAccount } from "@/store/account";
import { toErrorDto, type DataSource } from "./source";
import { spotProTauri } from "./spotProTauri";

// Rust backend (client/src-tauri). Commands are snake_case, args camelCase; failures
// reject with ErrorDto, normalised here so callers can always read `kind`.

/** The wallet on screen goes with every call: Rust refuses to sign when it isn't the one in use. */
const shownWallet = () => {
  const { pubkey, saved } = useAccount.getState().wallet;
  return pubkey ?? saved ?? null;
};

const call = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
  try {
    return await invoke<T>(cmd, { ...args, wallet: shownWallet() });
  } catch (e) {
    throw toErrorDto(e);
  }
};

const cgOff = (): Promise<never> =>
  Promise.reject({ kind: "rejected", code: "coingecko_off", message: "CoinGecko needs the Server data source" });

/** desk-server URL for Rust's own spot reads (backtests). */
export const setServerUrl = (url: string) => call<void>("set_server_url", { url });

export const tauriSource: DataSource = {
  kind: "rust",
  ...spotProTauri(call),

  markets: (venue) => call("markets", { venue }),
  tickers: (venue) => call("tickers", { venue }),
  events: () => call("events"),
  book: (venue, symbol) => call("book", { venue, symbol }),
  candles: (venue, symbol, interval, from, to) => call("candles", { venue, symbol, interval, from, to }),
  fundingHistory: (venue, symbol, from, to) => call("funding_history", { venue, symbol, from, to }),
  news: () => call("news"),
  impliedVol: (coin) => call("implied_vol", { coin }),
  calendar: (from, to) => call("calendar", { from, to }),

  account: (venue) => call("account", { venue }),
  desk: () => call("desk"),
  equityHistory: (from, to) => call("equity_history", { from, to }),
  venueFlows: (since) => call("venue_flows", { since }),
  tradeHistory: () => call("trade_history"),
  fills: (venue) => call("fills", { venue }),

  tradesCsvOpen: (name, csv) => call("trades_csv_open", { name, csv }),
  placeOrder: (venue, req, from) => call("place_order", { venue, req, from }),
  cancelOrder: (venue, symbol, venueOrderId, from) => call("cancel_order", { venue, symbol, venueOrderId, from }),
  moveOrder: (venue, venueOrderId, sizeLeft, req, from) => call("move_order", { venue, venueOrderId, sizeLeft: sizeLeft.toFixed(12), req, from }),
  setPositionTpsl: (venue, symbol, side, takeProfit, stopLoss, from) =>
    call("set_position_tpsl", { venue, symbol, side, takeProfit: takeProfit ?? null, stopLoss: stopLoss ?? null, from }),
  leverage: (venue, symbol) => call("leverage", { venue, symbol }),
  marginMode: (venue, symbol) => call("margin_mode", { venue, symbol }),
  setMarginMode: (venue, symbol, mode) => call("margin_mode_set", { venue, symbol, mode }),
  moveMargin: (venue, symbol, side, usd) => call("margin_move", { venue, symbol, side, usd }),
  venueTwapStart: (venue, req) => call("venue_twap_start", { venue, req }),
  venueTwapCancel: (venue, symbol, id) => call("venue_twap_cancel", { venue, symbol, id }),
  deadManGet: () => call("dead_man_get"),
  deadManSet: (minutes, onQuit) => call("dead_man_set", { minutes, onQuit }),
  phoenixFeeSet: (level) => call("phoenix_fee_set", { level }),
  cancelAll: (venue, symbol, from) => call("cancel_all", { venue, symbol: symbol ?? null, from }),
  orderStatus: (venue, clientId) => call("order_status", { venue, clientId }),
  placeOrders: (venue, reqs, from) => call("place_orders", { venue, reqs, from }),
  orderLog: () => call("order_log"),
  ownTransfers: () => call("own_transfers"),
  sendPrepare: (to, mint, amount) => call("send_prepare", { to, mint, amount }),
  sendApprove: (id, password) => call("send_approve", { id, password }),
  sendFunds: (id) => call("send_funds", { id }),
  venueTransfers: () => call("venue_transfers"),
  algoStart: (spec) => call("algo_start", { spec }),
  algoPause: (id) => call("algo_pause", { id }),
  algoResume: (id) => call("algo_resume", { id }),
  algoCancel: (id) => call("algo_cancel", { id }),
  algoList: () => call("algo_list"),
  panic: (kind) => call("panic_run", { kind }),
  onPanicAsk(cb) {
    // only this window's: a widget in its own window asks there
    const off = listen<PanicAsk>("panic-ask", (e) => cb(e.payload), { target: getCurrentWindow().label });
    return () => void off.then((f) => f());
  },
  panicAnswer: (id, ok) => call("panic_answer", { id, ok }),
  panicSlippageSet: (bps) => call("panic_slippage_set", { bps }),
  lossLimitGet: () => call("loss_limit_get"),
  lossLimitSet: (limitUsd, flatten) => call("loss_limit_set", { limitUsd, flatten }),
  noticesTake: () => call("notices_take"),
  onNotice(cb) {
    const off = listen("notice", () => cb());
    return () => void off.then((f) => f());
  },
  alertSend: (text) => call("alert_send", { text }),
  telegramGet: () => call("telegram_get"),
  telegramConnect: (token) => call("telegram_connect", { token }),
  telegramDisconnect: () => call("telegram_disconnect"),
  onQuitRequested(cb) {
    const off = listen<number>("quit-requested", (e) => cb(e.payload));
    return () => void off.then((f) => f());
  },
  quit: (force) => call("quit", { force }),
  updateCheck: () => call("update_check"),
  updateInstall: (version) => call("update_install", { version }),
  pairOpen: (spec) => call("pair_open", { spec }),
  pairClose: (id) => call("pair_close", { id }),
  pairs: () => call("pairs"),

  walletStatus: () => call("wallet_status"),
  walletCreate: (password, touchId, name) => call("wallet_create", { password, touchId, name }),
  walletImport: (secret, password, touchId, name) => call("wallet_import", { secret, password, touchId, name }),
  walletWatch: (pubkey, name) => call("wallet_watch", { pubkey, name }),
  walletExport: (password) => call("wallet_export", { password }),
  walletDisconnect: () => call("wallet_disconnect"),
  walletSwitch: (id, pause) => call("wallet_switch", { id, pause }),
  walletRename: (id, name) => call("wallet_rename", { id, name }),
  walletPhraseConfirmed: () => call("wallet_phrase_confirmed"),
  walletDelete: (password) => call("wallet_delete", { password }),
  walletTokens: () => call("wallet_tokens"),
  walletBalances: () => call("wallet_balances"),
  walletChangePassword: (oldPassword, newPassword) =>
    call("wallet_change_password", { old: oldPassword, new: newPassword }),
  walletSetTouchId: (enabled, password) => call("wallet_set_touch_id", { enabled, password }),
  walletMigrate: (password, touchId) => call("wallet_migrate", { password, touchId }),

  securityGet: () => call("security_get"),
  securitySet: (mode) => call("security_set", { mode }),
  unlockSession: (password) => call("session_unlock", { password }),
  confirmSensitive: (password) => call("session_confirm", { password }),
  confirmOrders: (orders, password) => call("session_confirm_orders", { orders, password }),
  lockSession: () => call("session_lock"),
  sessionStatus: () => call("session_status"),
  sessionActivity: () => call("session_activity"),
  onSessionLocked(cb) {
    const off = listen("session-locked", () => cb());
    return () => void off.then((f) => f());
  },

  phoenixRegister: () => call("phoenix_register"),
  phoenixFunds: (direction, asset, amount) => call(`phoenix_${direction}`, { asset, amount }),
  pacificaBindAgent: () => call("pacifica_bind_agent"),
  hyperliquidStart: () => call("hyperliquid_start"),
  hyperliquidCheck: (acceptAccount) => call("hyperliquid_check", { acceptAccount: acceptAccount ?? null }),
  hyperliquidLink: (secret) => call("hyperliquid_link", { secret }),
  hyperliquidUnlink: () => call("hyperliquid_unlink"),
  pacificaClaimAccess: (code) => call("pacifica_claim_access", { code }),
  pacificaWithdraw: (amount) => call("pacifica_withdraw", { amount }),
  pacificaDeposit: (amount) => call("pacifica_deposit", { amount }),
  jupiterClaim: (positionPubkey) => call("jupiter_claim", { positionPubkey }),
  predictionQuote: (symbol, side, outcome, size) => call("prediction_quote", { symbol, side, outcome, size }),

  // CoinGecko lives on desk-server only
  cgStatus: async () => ({ status: "off" }),
  spotSearch: cgOff,
  coin: cgOff,
  tokenOverview: cgOff,
  tokenPools: cgOff,
  pool: cgOff,
  pools: cgOff,
  poolFilter: cgOff,
  trendingPools: cgOff,
  poolCandles: cgOff,
  poolTrades: cgOff,
  tokenSafety: cgOff,
  tokenHolders: cgOff,
  topTraders: cgOff,
  walletHoldings: cgOff,
  walletPnl: cgOff,
  walletTrades: cgOff,
  launches: cgOff,
  launchScores: cgOff,
  graduating: cgOff,
  derivatives: cgOff,
  derivHistory: cgOff,
  rwa: cgOff,
  sectors: cgOff,
  cgNews: cgOff,
  insights: cgOff,
  cohort: cgOff,
  spotQuote: (req) => call("spot_quote", { req }),
  spotSwap: (quoteId, fee, refuseFreezable, from) => call("spot_swap", { quoteId, fee, refuseFreezable, from }),
  spotUnconfirmed: (recorded) => call("spot_unconfirmed", { recorded }),
  spotBalance: (mint) => call("spot_balance", { mint }),
  lpPositions: () => call("lp_positions"),

  backtestRun(spec, onEvent) {
    const channel = new Channel<BacktestEvent>();
    channel.onmessage = onEvent;
    return call("backtest_run", { spec, channel });
  },
  backtestCohort(spec, onEvent) {
    const channel = new Channel<BacktestEvent>();
    channel.onmessage = onEvent;
    return call("backtest_cohort", { spec, channel });
  },
  backtestCancel: (id) => call("backtest_cancel", { id }),
  backtestRuns: () => call("backtest_runs"),
  backtestResult: (id) => call("backtest_result", { id }),
  backtestTables: (id) => call("backtest_tables", { id }),
  backtestTable: (id, file) => call("backtest_table", { id, file }),
  backtestTableOpen: (id, file) => call("backtest_table_open", { id, file }),
  backtestReveal: (id) => call("backtest_reveal", { id }),
  strategies: () => call("strategies"),
  strategyRead: (name) => call("strategy_read", { name }),
  strategyWrite: (name, code) => call("strategy_write", { name, code }),
  strategyDelete: (name) => call("strategy_delete", { name }),
  strategyOpenExternal: (name, app) => call("strategy_open_external", { name, app }),
  async strategyWatch(name, onChange) {
    const channel = new Channel<number>();
    let live = true;
    channel.onmessage = (ms) => live && onChange(ms);
    await call("strategy_watch", { name, channel });
    return () => {
      live = false;
      void call("strategy_unwatch").catch((e) => console.error("strategy_unwatch failed", e));
    };
  },
  strategyRuns: () => call("strategy_runs"),
  strategyPaper: (backtestId) => call("strategy_paper", { backtestId }),
  strategyGoLive: (paperId, limits) => call("strategy_go_live", { paperId, limits }),
  strategyResume: (id) => call("strategy_resume", { id }),
  strategyStop: (id) => call("strategy_stop", { id }),
  backtestWindowOpen: () => call("backtest_window_open"),
  lspStart(onMessage) {
    const channel = new Channel<string>();
    channel.onmessage = onMessage;
    return call("lsp_start", { channel });
  },
  lspSend: (message) => call("lsp_send", { message }),

  openStream(onEvent) {
    // Rust batches: one message = the events of one ~50ms tick, in order
    const channel = new Channel<StreamEvent[]>();
    let open = true;
    channel.onmessage = (batch) => open && batch.forEach(onEvent);
    void call("stream_open", { channel }).catch((e) => console.error("stream_open failed", e));
    // Rust drops the old channel when a new one opens; closing just stops listening
    return () => {
      open = false;
    };
  },
  setSubs(subs) {
    void call("stream_set", { subs }).catch((e) => console.error("stream_set failed", e));
  },
  reconnect: (venue) => call("venue_restart", { venue }),
};
