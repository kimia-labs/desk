import type {
  Book,
  CalendarEvent,
  Candle,
  CohortPools,
  CoinRef,
  DerivSnapshot,
  DerivTicker,
  Desk,
  ErrorDto,
  Fill,
  GraduationRow,
  Insight,
  LaunchEvent,
  LpPosition,
  Market,
  NewsItem,
  OrderRequest,
  OrderResult,
  OrderSide,
  PoolInfo,
  PoolTrade,
  PredictionEvent,
  PredictionQuote,
  RwaQuote,
  SectorMove,
  SecurityMode,
  Side,
  Size,
  SpotHit,
  SpotQuote,
  SpotQuoteRequest,
  StreamEvent,
  Sub,
  Ticker,
  TokenHolders,
  TokenOverview,
  TokenSafety,
  TopTrader,
  TpSl,
  Venue,
  VenueAccount,
  WalletBalances,
  WalletCreated,
  WalletHoldings,
  WalletPnl,
  WalletStatus,
  WalletTradesPage,
} from "@/model";
import type {
  AlgoSpec,
  AlgoState,
  BacktestEvent,
  BacktestResult,
  BtTable,
  BtTableText,
  EquityPoint,
  FundingRate,
  OrderOutcome,
  PairSpec,
  PairState,
  RunSpec,
  CohortSpec,
  RunSummary,
  SessionStatus,
} from "@/gen";

// The UI's only door to data. `mock.ts` and `tauri.ts` implement it; nothing else
// imports either. Every method rejects with ErrorDto.

/** `1s` exists only for spot tokens (venue `solana`); perp venues reject it. */
export type Interval = "1s" | "1m" | "5m" | "15m" | "1h" | "4h" | "1d";
/** server = market data from desk-server, everything else from rust. */
export type DataSourceKind = "mock" | "rust" | "server";
/** Build-time default (`VITE_DESK_SERVER_URL`); a URL saved in settings wins. */
export const DEFAULT_SERVER_URL = import.meta.env.VITE_DESK_SERVER_URL || "http://localhost:8080";
export const serverUrlOr = (saved?: string) => saved?.trim() || DEFAULT_SERVER_URL;
export type DevVenueState = "live" | "frozen" | "error";
export const DEV_ORDER_STATES = [
  "none",
  "unknown",
  "pending",
  "partially_filled",
  "rejected",
  "geo_blocked",
  "not_onboarded",
  "rate_limited",
  "signer",
] as const;
export type DevOrderState = (typeof DEV_ORDER_STATES)[number];

/** desk-server's CoinGecko state; "off" = no key on the server, or a source without the server. */
export type CgStatus = { status: "ok" | "auth_failed" | "exhausted" | "off"; spentToday?: number; budgetToday?: number };
/** Megafilter on Solana; `sort` is a CoinGecko sort key (`pool_created_at_desc`, ...). */
export type PoolFilter = { dexes?: string[]; sort?: string; fdvMin?: number; page?: number };
/** Mock only: what every CoinGecko method answers (empty: [] or not_found). */
export type DevCgState = "data" | "empty" | "loading" | "off";

export interface DataSource {
  kind: DataSourceKind;
  // market data
  markets(venue: Venue): Promise<Market[]>;
  tickers(venue: Venue): Promise<Ticker[]>;
  events(): Promise<PredictionEvent[]>;
  book(venue: Venue, symbol: string): Promise<Book>;
  /** from/to: unix seconds */
  candles(venue: Venue, symbol: string, interval: Interval, from: number, to: number): Promise<Candle[]>;
  /** Settled hourly rates over [from, to] (unix ms), oldest first. Venues without history reject ("rejected", code unsupported). */
  fundingHistory(venue: Venue, symbol: string, from: number, to: number): Promise<FundingRate[]>;
  news(): Promise<NewsItem[]>;
  /** from/to: unix ms; soonest first */
  calendar(from: number, to: number): Promise<CalendarEvent[]>;
  // account
  account(venue: Venue): Promise<VenueAccount>;
  desk(): Promise<Desk>;
  /** Connected wallet's summed equity over [from, to] (unix ms). Only covers time the app was open; [] with no wallet. */
  equityHistory(from: number, to: number): Promise<EquityPoint[]>;
  /** own recent fills, newest first; rejects on venues without a history source */
  fills(venue: Venue): Promise<Fill[]>;
  // trading
  placeOrder(venue: Venue, req: OrderRequest): Promise<OrderResult>;
  cancelOrder(venue: Venue, symbol: string, venueOrderId: string): Promise<void>;
  /**
   * Perps: set or replace TP/SL on the open position (side long/short). A missing leg is left
   * as is; remove a leg by cancelling its trigger row in openOrders. Rejects code "unsupported".
   */
  setPositionTpsl(venue: Venue, symbol: string, side: Side, takeProfit?: TpSl | null, stopLoss?: TpSl | null): Promise<void>;
  /** Cancels open orders on one symbol or all; resolves to the count. Rejects code "unsupported". */
  cancelAll(venue: Venue, symbol?: string): Promise<number>;
  /** null = provably dead (safe to re-place); rejects "unknown" = keep checking */
  orderStatus(venue: Venue, clientId: string): Promise<OrderResult | null>;
  /** One signing for the batch; one outcome per request, in order. Unknown errors: check with orderStatus. */
  placeOrders(venue: Venue, reqs: OrderRequest[]): Promise<OrderOutcome[]>;
  // algos (run in Rust; die with the app, restored paused)
  algoStart(spec: AlgoSpec): Promise<AlgoState>;
  algoPause(id: string): Promise<void>;
  /** Paused or restored algos; signs like a new start. */
  algoResume(id: string): Promise<AlgoState>;
  algoCancel(id: string): Promise<void>;
  algoList(): Promise<AlgoState[]>;
  // funding-arb pairs (run in Rust; progress streams as `pair` events)
  /** Checks both venues first (nothing sent on a failed check), then both legs at once. */
  pairOpen(spec: PairSpec): Promise<PairState>;
  /** Both legs reduce-only; open or unhedged pairs. */
  pairClose(id: string): Promise<PairState>;
  /** Every pair, newest first (closed and failed too). */
  pairs(): Promise<PairState[]>;
  // wallet
  walletStatus(): Promise<WalletStatus>;
  /**
   * Reconnects a stored wallet (no phrase), else makes a new one: `phrase` = its 12 words, shown once.
   * `password` (any non-empty) sets the encrypted wallet file's password on first use, else must match it.
   */
  walletCreate(password: string, touchId: boolean): Promise<WalletCreated>;
  /** `secret`: 12/24-word phrase or base58 private key (Phantom export). Same password rule as walletCreate. */
  walletImport(secret: string, password: string, touchId: boolean): Promise<WalletStatus>;
  /** Watch-only: no password. */
  walletWatch(pubkey: string): Promise<WalletStatus>;
  /** Always asks: Touch ID when `password` is omitted. Rejects "signer" "password required" without Touch ID. */
  walletExport(password?: string): Promise<string>;
  /** Stop using the wallet; the key stays stored (status.saved). walletCreate reconnects it. */
  walletDisconnect(): Promise<WalletStatus>;
  /** Deletes the key (and the wallet file) for good: confirm in the UI and offer Export first. Asks like walletExport. */
  walletDelete(password?: string): Promise<WalletStatus>;
  /** SOL + USDC held by the wallet itself (not at a venue). Works watch-only; rejects "auth" with no wallet. One RPC round trip: poll ≤ every 30 s. */
  walletBalances(): Promise<WalletBalances>;
  walletChangePassword(oldPassword: string, newPassword: string): Promise<void>;
  /** Turning Touch ID on or off needs the password. */
  walletSetTouchId(enabled: boolean, password: string): Promise<WalletStatus>;
  /** status.storage "keychain" only: moves the wallet into the encrypted file (one Touch ID). */
  walletMigrate(password: string, touchId: boolean): Promise<WalletStatus>;
  // security
  securityGet(): Promise<SecurityMode>;
  securitySet(mode: SecurityMode): Promise<void>;
  /**
   * Touch ID (no `password`) or the password loads every trade key. No-op if unlocked / every_trade / watch-only.
   * Rejects "signer": "cancelled", "wrong password", or "password required" (Touch ID off: ask for the password).
   */
  unlockSession(password?: string): Promise<void>;
  /**
   * Call right before a deposit / withdraw / venue setup (Pacifica bind, Phoenix register, claim):
   * approves that one signature for 60 s. Without it a password-only wallet rejects "password required".
   */
  confirmSensitive(password?: string): Promise<void>;
  /** Wipes trade keys from memory now; fires onSessionLocked. */
  lockSession(): Promise<void>;
  /** lockAt: unix ms the idle auto-lock fires (absent when locked or until quit). */
  sessionStatus(): Promise<SessionStatus>;
  /** UI input: restarts the idle timer. Throttle (≤1/30s); signatures also reset it. */
  sessionActivity(): Promise<void>;
  /** Trade keys left memory (idle, sleep, screen lock, lockSession, mode change). Returns unsubscribe. */
  onSessionLocked(cb: () => void): () => void;
  // venue setup
  phoenixRegister(): Promise<void>;
  /** amount: decimal string. Resolves to the tx signature. */
  phoenixFunds(direction: "deposit" | "withdraw", asset: "USDC" | "SOL", amount: string): Promise<string>;
  pacificaBindAgent(): Promise<void>;
  /** Rust code `beta_access_required` → redeem here */
  pacificaClaimAccess(code: string): Promise<void>;
  /** USDC decimal string; main key, always prompts. Never auto-retry on unknown. */
  pacificaWithdraw(amount: string): Promise<void>;
  /**
   * On-chain USDC deposit (≥ 10) from the main wallet into its Pacifica account. Resolves to the
   * tx signature once confirmed on Solana; Pacifica credits it shortly after (watch `desk`).
   * Main key, always prompts. Never auto-retry on "unknown".
   */
  pacificaDeposit(amount: string): Promise<string>;
  jupiterClaim(positionPubkey: string): Promise<void>;
  /**
   * Jupiter Predict order preview from the live Polymarket book: contracts, avg price, Jupiter fee
   * (2%) + Polymarket fee, total. Buys: size {unit:"usd"} = deposit, fees come OUT of it; sells:
   * {unit:"base"} = contracts. No wallet needed. Re-quote on size/side/outcome change and every
   * few seconds while the ticket is open (one book + cached fee rate per call).
   */
  predictionQuote(symbol: string, side: OrderSide, outcome: Side, size: Size): Promise<PredictionQuote>;
  // backtests (run on this machine; market data fetched per run, nothing cached)
  /** Starts a run; `onEvent` gets fetching/waiting/running/log, then exactly one `done`. Resolves to the run id. */
  backtestRun(spec: RunSpec, onEvent: (e: BacktestEvent) => void): Promise<string>;
  /** Runs the strategy on each recorded launch (cost-guarded); `onEvent` gets `cohort` progress, then one `cohortDone`. Cancel with `backtestCancel`. */
  backtestCohort(spec: CohortSpec, onEvent: (e: BacktestEvent) => void): Promise<string>;
  backtestCancel(id: string): Promise<void>;
  /** Past runs (newest 50), newest first. */
  backtestRuns(): Promise<RunSummary[]>;
  /** Trades, equity and stats of a `done` run. */
  backtestResult(id: string): Promise<BacktestResult>;
  /** The run's CSV tables: engine output (every trade, per-bar equity), the strategy's `kimia.table`s, the market data (newest 5 runs only). */
  backtestTables(id: string): Promise<BtTable[]>;
  /** One table's CSV text, capped at ~2 MB (`truncated`: open it in a spreadsheet for all rows). */
  backtestTable(id: string, file: string): Promise<BtTableText>;
  /** Opens the table in the default .csv app (Numbers, Excel). */
  backtestTableOpen(id: string, file: string): Promise<void>;
  /** Shows the run's folder (all its CSVs) in Finder. */
  backtestReveal(id: string): Promise<void>;
  /** Strategy file names (no `.py`), sorted. Names: letters, digits, - and _. */
  strategies(): Promise<string[]>;
  strategyRead(name: string): Promise<string>;
  strategyWrite(name: string, code: string): Promise<void>;
  strategyDelete(name: string): Promise<void>;
  /** Opens the file in `app` (e.g. "Visual Studio Code") or the default .py editor. */
  strategyOpenExternal(name: string, app?: string): Promise<void>;
  /**
   * `onChange(modifiedMs)` fires when the file changes on disk (0 = deleted): reload it, rerun
   * if the user asked for run-on-save. One watch at a time; resolves to a stop function.
   */
  strategyWatch(name: string, onChange: (modifiedMs: number) => void): Promise<() => void>;
  /** Shows the Backtest window (`?window=backtest`), creating it on first use. */
  backtestWindowOpen(): Promise<void>;
  /**
   * Starts (or restarts) the editor's Python language server (jedi, sandboxed; dies with the
   * Backtest window). `onMessage` gets each LSP JSON message. Resolves to the workspace root URI
   * (the strategies folder; files are `<root>/<name>.py`). Mock rejects: no server in a browser.
   */
  lspStart(onMessage: (message: string) => void): Promise<string>;
  /** One LSP JSON message to the server. */
  lspSend(message: string): Promise<void>;
  // CoinGecko via desk-server. Without it (no key, Direct source) every call rejects code "coingecko_off".
  cgStatus(): Promise<CgStatus>;
  /** ≥ 2 chars or a mint. */
  spotSearch(query: string): Promise<SpotHit[]>;
  coin(id: string): Promise<CoinRef>;
  /** Also lists the token as a `solana` market. */
  tokenOverview(mint: string): Promise<TokenOverview>;
  tokenPools(mint: string): Promise<PoolInfo[]>;
  pool(address: string): Promise<PoolInfo>;
  /** ≤ 50 addresses. */
  pools(addresses: string[]): Promise<PoolInfo[]>;
  poolFilter(filter: PoolFilter): Promise<PoolInfo[]>;
  trendingPools(): Promise<PoolInfo[]>;
  /** from/to: unix seconds, oldest first. */
  poolCandles(pool: string, interval: Interval, from: number, to: number): Promise<Candle[]>;
  /** Newest first; trades below `minUsd` dropped. */
  poolTrades(pool: string, minUsd?: number): Promise<PoolTrade[]>;
  tokenSafety(mint: string): Promise<TokenSafety>;
  tokenHolders(mint: string): Promise<TokenHolders>;
  topTraders(mint: string): Promise<TopTrader[]>;
  walletHoldings(address: string): Promise<WalletHoldings>;
  /** All-time, as CoinGecko reports it: never part of period PnL. */
  walletPnl(address: string): Promise<WalletPnl>;
  /** `cursor`: the previous page's `next`. */
  walletTrades(address: string, cursor?: string): Promise<WalletTradesPage>;
  /** Recorded launches, newest first. */
  launches(): Promise<LaunchEvent[]>;
  /** ≤ 10 mints; ones not scored yet are left out. */
  launchScores(mints: string[]): Promise<Pick<TokenSafety, "mint" | "gtScore" | "isNsfw">[]>;
  graduating(fdvMin?: number): Promise<GraduationRow[]>;
  derivatives(): Promise<DerivTicker[]>;
  /** from/to: unix seconds. */
  derivHistory(exchange: string, symbol: string, from: number, to: number): Promise<DerivSnapshot[]>;
  rwa(): Promise<RwaQuote[]>;
  sectors(): Promise<SectorMove[]>;
  cgNews(): Promise<NewsItem[]>;
  insights(): Promise<Insight[]>;
  /** Pools recorded by the launch recorder, created in [from, to] (unix seconds). */
  cohort(from: number, to: number, dexes?: string[]): Promise<CohortPools>;
  // spot and LP on this device (Rust signs; quotes never leave it)
  /** Jupiter quote; `quoteId` is single use and expires at `expiresAt`. */
  spotQuote(req: SpotQuoteRequest): Promise<SpotQuote>;
  /** Swaps a stored quote. Never auto-retry on "unknown". */
  spotSwap(quoteId: string): Promise<OrderResult>;
  /** Orca positions of the connected wallet. */
  lpPositions(): Promise<LpPosition[]>;
  // streams
  /** Replaces any previous stream; first event is `desk`. Returns close. */
  openStream(onEvent: (e: StreamEvent) => void): () => void;
  /** Full desired set every time; the source diffs. */
  setSubs(subs: Sub[]): void;
  /** Drop the venue's live connection and reconnect now (feed Retry). */
  reconnect(venue: Venue): Promise<void>;
  /** Mock only: force venue feed states and order outcomes for the Dev tab. */
  dev?: {
    setVenue(venue: Venue, state: DevVenueState): void;
    forceOrder(state: DevOrderState): void;
    forcedOrder(): DevOrderState;
    setCg(state: DevCgState): void;
  };
}

/** Active source. Live binding: set once by `initSource` before the app renders data. */
export let source: DataSource;

/** `serverUrl`: the saved setting; empty = DEFAULT_SERVER_URL. */
export async function initSource(kind: DataSourceKind, serverUrl?: string) {
  // lazy: the mock path never loads @tauri-apps/api
  if (kind === "mock") source = (await import("./mock")).mockSource;
  else {
    const { tauriSource: local, setServerUrl } = await import("./tauri");
    const url = serverUrlOr(serverUrl);
    void setServerUrl(url).catch((e) => console.error("set_server_url failed", e));
    source = kind === "rust" ? local : (await import("./server")).serverSource(url, { local });
  }
  return source;
}

/** Desktop app (Rust signs, Touch ID is native): true for both rust and server. */
export const isDesktopSource = (s: DataSource | undefined) => s !== undefined && s.kind !== "mock";

export function isErrorDto(e: unknown): e is ErrorDto {
  return typeof e === "object" && e !== null && "kind" in e && "message" in e;
}

/** Any rejection → ErrorDto (a non-DTO throw is a bug or transport failure → "other"). */
export function toErrorDto(e: unknown): ErrorDto {
  if (isErrorDto(e)) return e;
  return { kind: "other", message: e instanceof Error ? e.message : String(e) };
}
