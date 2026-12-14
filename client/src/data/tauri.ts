import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BacktestEvent } from "@/gen";
import type { StreamEvent } from "@/model";
import { toErrorDto, type DataSource } from "./source";

// Rust backend (client/src-tauri). Commands are snake_case, args camelCase; failures
// reject with ErrorDto, normalised here so callers can always read `kind`.

const call = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
  try {
    return await invoke<T>(cmd, args);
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

  markets: (venue) => call("markets", { venue }),
  tickers: (venue) => call("tickers", { venue }),
  events: () => call("events"),
  book: (venue, symbol) => call("book", { venue, symbol }),
  candles: (venue, symbol, interval, from, to) => call("candles", { venue, symbol, interval, from, to }),
  fundingHistory: (venue, symbol, from, to) => call("funding_history", { venue, symbol, from, to }),
  news: () => call("news"),
  calendar: (from, to) => call("calendar", { from, to }),

  account: (venue) => call("account", { venue }),
  desk: () => call("desk"),
  equityHistory: (from, to) => call("equity_history", { from, to }),
  fills: (venue) => call("fills", { venue }),

  placeOrder: (venue, req) => call("place_order", { venue, req }),
  cancelOrder: (venue, symbol, venueOrderId) => call("cancel_order", { venue, symbol, venueOrderId }),
  setPositionTpsl: (venue, symbol, side, takeProfit, stopLoss) =>
    call("set_position_tpsl", { venue, symbol, side, takeProfit: takeProfit ?? null, stopLoss: stopLoss ?? null }),
  cancelAll: (venue, symbol) => call("cancel_all", { venue, symbol: symbol ?? null }),
  orderStatus: (venue, clientId) => call("order_status", { venue, clientId }),
  placeOrders: (venue, reqs) => call("place_orders", { venue, reqs }),
  algoStart: (spec) => call("algo_start", { spec }),
  algoPause: (id) => call("algo_pause", { id }),
  algoResume: (id) => call("algo_resume", { id }),
  algoCancel: (id) => call("algo_cancel", { id }),
  algoList: () => call("algo_list"),
  pairOpen: (spec) => call("pair_open", { spec }),
  pairClose: (id) => call("pair_close", { id }),
  pairs: () => call("pairs"),

  walletStatus: () => call("wallet_status"),
  walletCreate: (password, touchId) => call("wallet_create", { password, touchId }),
  walletImport: (secret, password, touchId) => call("wallet_import", { secret, password, touchId }),
  walletWatch: (pubkey) => call("wallet_watch", { pubkey }),
  walletExport: (password) => call("wallet_export", { password }),
  walletDisconnect: () => call("wallet_disconnect"),
  walletDelete: (password) => call("wallet_delete", { password }),
  walletBalances: () => call("wallet_balances"),
  walletChangePassword: (oldPassword, newPassword) =>
    call("wallet_change_password", { old: oldPassword, new: newPassword }),
  walletSetTouchId: (enabled, password) => call("wallet_set_touch_id", { enabled, password }),
  walletMigrate: (password, touchId) => call("wallet_migrate", { password, touchId }),

  securityGet: () => call("security_get"),
  securitySet: (mode) => call("security_set", { mode }),
  unlockSession: (password) => call("session_unlock", { password }),
  confirmSensitive: (password) => call("session_confirm", { password }),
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
  spotSwap: (quoteId) => call("spot_swap", { quoteId }),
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
