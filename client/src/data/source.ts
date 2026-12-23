import { useMarket } from "@/store/market";
import type { SpotProSource } from "./spotPro";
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
  LossLimit,
  OptionIv,
  TelegramStatus,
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
  SentOrder,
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
  TokenBalance,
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
  HyperliquidCheck,
  MoveOutcome,
  OrderOutcome,
  PairSpec,
  PriorityFee,
  PairState,
  RunSpec,
  CohortSpec,
  DeadManStatus,
  MarginMode,
  PhoenixFee,
  TwapRequest,
  RunSummary,
  SessionStatus,
  StrategyLimits,
  StrategyRun,
  SwapCheck,
  UpdateStatus,
  VenueFlows,
  VenueHistory,
  VenueTransfers,
  OwnMove,
  SendPreview,
  OrderFrom,
  PanicAsk,
  PanicKind,
  PanicReport,
  OrderLogEntry,
  WalletToken,
} from "@/gen";

// The UI's only door to data. `mock.ts` and `tauri.ts` implement it; nothing else
// imports either. Every method rejects with ErrorDto.

/** `1s` exists only for spot tokens (venue `solana`); perp venues reject it. */
export type Interval = "1s" | "1m" | "3m" | "5m" | "15m" | "30m" | "1h" | "4h" | "1d";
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
  "every_other_rejected",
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

export interface DataSource extends SpotProSource {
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
  /** Listed options' implied volatility, BTC and ETH only (others reject, code unsupported). */
  impliedVol(coin: string): Promise<OptionIv[]>;
  /** from/to: unix ms; soonest first */
  calendar(from: number, to: number): Promise<CalendarEvent[]>;
  // account
  account(venue: Venue): Promise<VenueAccount>;
  desk(): Promise<Desk>;
  /** Connected wallet's summed equity over [from, to] (unix ms). Only covers time the app was open; [] with no wallet. */
  equityHistory(from: number, to: number): Promise<EquityPoint[]>;
  /** Deposits, withdrawals and funding of each venue since `since` (unix ms); null = the venue's record is unknown. */
  venueFlows(since: number): Promise<VenueFlows[]>;
  /**
   * Every own trade and funding payment on the perp venues, kept on disk, brought up to date
   * first. The first read of a busy account can take minutes.
   */
  tradeHistory(): Promise<VenueHistory[]>;
  /** own recent fills, newest first; rejects on venues without a history source */
  fills(venue: Venue): Promise<Fill[]>;
  /** Saves a trades CSV (`name`: letters, digits and -, no extension) and opens it in the default .csv app. */
  tradesCsvOpen(name: string, csv: string): Promise<void>;
  // trading
  /** `from` on these: where in Desk it came from, for the order log. */
  placeOrder(venue: Venue, req: OrderRequest, from?: OrderFrom): Promise<SentOrder>;
  cancelOrder(venue: Venue, symbol: string, venueOrderId: string, from?: OrderFrom): Promise<void>;
  /**
   * Swaps a resting order for `req`; what filled of it since `sizeLeft` was read comes off `req`'s size.
   * Resolves once the old order is gone: the new one, or why there is none. Rejects while the old one
   * stands; on "unknown" either may rest, so never retry.
   */
  moveOrder(venue: Venue, venueOrderId: string, sizeLeft: number, req: OrderRequest, from?: OrderFrom): Promise<MoveOutcome>;
  /**
   * Perps: set or replace TP/SL on the open position (side long/short). A missing leg is left
   * as is; remove a leg by cancelling its trigger row in openOrders. Rejects code "unsupported".
   */
  setPositionTpsl(venue: Venue, symbol: string, side: Side, takeProfit?: TpSl | null, stopLoss?: TpSl | null, from?: OrderFrom): Promise<void>;
  /** Leverage the account has on this market; null where the venue has no such setting (Phoenix). */
  leverage(venue: Venue, symbol: string): Promise<number | null>;
  /** Cross or isolated for new orders here; null: the venue has no choice or didn't say. */
  marginMode(venue: Venue, symbol: string): Promise<MarginMode | null>;
  /** Venues refuse it while a position (some: an order) is open in the other mode. */
  setMarginMode(venue: Venue, symbol: string, mode: MarginMode): Promise<void>;
  /** Isolated position: `usd` more margin, below 0 takes some out. Not retried: a repeat would move it twice. */
  moveMargin(venue: Venue, symbol: string, side: Side, usd: string): Promise<void>;
  /** A TWAP the venue runs itself: it goes on while Desk is closed. Resolves to its id; rejects "unknown" when that can't be told. */
  venueTwapStart(venue: Venue, req: TwapRequest): Promise<string>;
  venueTwapCancel(venue: Venue, symbol: string, id: string): Promise<void>;
  /** Hyperliquid cancels every order there, stop-losses too, when Desk stops renewing it. */
  deadManGet(): Promise<DeadManStatus>;
  /** `minutes` null: off. `onQuit`: leave it running after a normal quit. */
  deadManSet(minutes: number | null, onQuit: boolean): Promise<DeadManStatus>;
  /** Highest network fee Phoenix orders may pay. The window keeps the choice and sends it at every start. */
  phoenixFeeSet(level: PhoenixFee): Promise<void>;
  /** Cancels open orders on one symbol or all; TP/SL stay. Resolves to the count, rejects when any was refused. */
  cancelAll(venue: Venue, symbol?: string, from?: OrderFrom): Promise<number>;
  /** null = provably dead (safe to re-place); rejects "unknown" = keep checking */
  orderStatus(venue: Venue, clientId: string): Promise<OrderResult | null>;
  /** One signing for the batch; one outcome per request, in order. Unknown errors: check with orderStatus. */
  placeOrders(venue: Venue, reqs: OrderRequest[], from?: OrderFrom): Promise<OrderOutcome[]>;
  /** Every order, cancel and stop Desk sent, newest first, from every wallet on this Mac. */
  orderLog(): Promise<OrderLogEntry[]>;
  /** Deposits, withdrawals and sends Desk made for this wallet, newest first; unknown results are looked up again. */
  ownTransfers(): Promise<OwnMove[]>;
  /** Checks address and amount and shows what a send would do; signs nothing. `mint` null: SOL. `amount`: exact decimal string. */
  sendPrepare(to: string, mint: string | null, amount: string): Promise<SendPreview>;
  /** Touch ID, or the password, for that one send (60 s). No session or other approval covers it. */
  sendApprove(id: string, password?: string): Promise<void>;
  /** Sends it once; the transaction signature. Never retry "unknown": ownTransfers settles it. */
  sendFunds(id: string): Promise<string>;
  /** Every transfer the perp venues list. Pages through the whole list: poll rarely. */
  venueTransfers(): Promise<VenueTransfers[]>;
  // algos (run in Rust; die with the app, restored paused)
  algoStart(spec: AlgoSpec): Promise<AlgoState>;
  algoPause(id: string): Promise<void>;
  /** Paused or restored algos; signs like a new start. */
  algoResume(id: string): Promise<AlgoState>;
  algoCancel(id: string): Promise<void>;
  algoList(): Promise<AlgoState[]>;
  // safety
  /**
   * Stops what trades by itself but trailing stops and spot stop-losses, then cancels or closes. Rust does it all, also
   * without this window: it asks through `onPanicAsk`, and sends what is left as a notice.
   */
  panic(kind: PanicKind): Promise<PanicReport>;
  /** The unlock or an approval is needed to go on. Comes again every second, same id, until answered. Returns unsubscribe. */
  onPanicAsk(cb: (ask: PanicAsk) => void): () => void;
  panicAnswer(id: string, ok: boolean): Promise<void>;
  /** The market-order cap; Rust's own closes never use less than 3%. The window sends it at every start and change. */
  panicSlippageSet(bps: number): Promise<void>;
  /** Today's perp PnL against the daily loss limit. Rust enforces it on every opening trade (code "loss_limit"). */
  lossLimitGet(): Promise<LossLimit>;
  /** null removes it. `flatten`: close everything when it is hit. Rejects while today's limit is reached. */
  lossLimitSet(limitUsd: number | null, flatten: boolean): Promise<LossLimit>;
  /** Things the user must know that no call returned (already sent as a notification); each once. */
  noticesTake(): Promise<string[]>;
  /** There are new ones to take. Returns unsubscribe. */
  onNotice(cb: () => void): () => void;
  /** macOS notification, plus Telegram when connected; rejects only when Telegram failed. */
  alertSend(text: string): Promise<void>;
  telegramGet(): Promise<TelegramStatus>;
  /** Links the bot to whoever messaged it last and sends them a test message. */
  telegramConnect(token: string): Promise<TelegramStatus>;
  telegramDisconnect(): Promise<TelegramStatus>;
  /** The user tried to quit with this many algos, live strategies and pairs at work. Returns unsubscribe. */
  onQuitRequested(cb: (running: number) => void): () => void;
  /** Pauses algos and live strategies, then ends the app. Stays open when that leaves orders or trades behind, and resolves to them, unless `force`. */
  quit(force: boolean): Promise<string[]>;
  // funding-arb pairs (run in Rust; progress streams as `pair` events)
  /** Checks both venues first (nothing sent on a failed check), then both legs at once. */
  pairOpen(spec: PairSpec): Promise<PairState>;
  /** Both legs reduce-only; open or unhedged pairs. */
  pairClose(id: string): Promise<PairState>;
  /** Every pair, newest first (closed and failed too). */
  pairs(): Promise<PairState[]>;
  // app updates (signed; off in builds without an update key)
  updateCheck(): Promise<UpdateStatus>;
  /** Only on the user's click. Restarts Desk when it worked; rejects "algos_running" while algos run. */
  updateInstall(version: string): Promise<void>;
  // wallet
  walletStatus(): Promise<WalletStatus>;
  /**
   * Reconnects a stored wallet (no phrase), else makes a new one: `phrase` = its 12 words, shown once.
   * `password` (any non-empty) sets the encrypted wallet file's password on first use, else must match it.
   * `name` (here, import and watch): adds another wallet beside the others and uses it. Refused
   * (code "algos_running") while this wallet's algos run, and for one already here ("wallet_exists").
   */
  walletCreate(password: string, touchId: boolean, name?: string): Promise<WalletCreated>;
  /** `secret`: 12/24-word phrase or base58 private key (Phantom export). Same password rule as walletCreate. */
  walletImport(secret: string, password: string, touchId: boolean, name?: string): Promise<WalletStatus>;
  /** Watch-only: no password. */
  walletWatch(pubkey: string, name?: string): Promise<WalletStatus>;
  /** Always asks: Touch ID when `password` is omitted. Rejects "signer" "password required" without Touch ID. */
  walletExport(password?: string): Promise<string>;
  /** Stop using the wallet; the key stays stored (status.saved). walletCreate reconnects it. */
  walletDisconnect(): Promise<WalletStatus>;
  /** Uses another wallet of status.wallets and locks this one. `pause`: pause its running algos first, else "algos_running". */
  walletSwitch(id: string, pause: boolean): Promise<WalletStatus>;
  walletRename(id: string, name: string): Promise<WalletStatus>;
  /** The user confirmed the wallet's phrase or exported its key: clears needsBackup. */
  walletPhraseConfirmed(): Promise<WalletStatus>;
  /** Deletes the shown wallet's key (with the last wallet, the file too) for good: confirm in the UI and offer Export first. Asks like walletExport. */
  walletDelete(password?: string): Promise<WalletStatus>;
  /** SOL + USDC held by the wallet itself (not at a venue). Works watch-only; rejects "auth" with no wallet. One RPC round trip: poll ≤ every 30 s. */
  walletBalances(): Promise<WalletBalances>;
  /** Tokens in the wallet besides SOL and USDC. Heavier than walletBalances: poll ≤ every 60 s. */
  walletTokens(): Promise<WalletToken[]>;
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
  /** Every-trade mode, right before sending several orders for one click: approves exactly these, each once, for 60 s. */
  confirmOrders(orders: [Venue, OrderRequest][], password?: string): Promise<void>;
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
  /** Makes a Hyperliquid API wallet key in the vault; status.hyperliquidPending is its address, for the user to approve. */
  hyperliquidStart(): Promise<WalletStatus>;
  /**
   * Asks Hyperliquid (read-only) about the waiting API wallet and links it once approved; with none
   * waiting, about the linked one. `acceptAccount` = the user's yes to an `other_account` answer.
   */
  hyperliquidCheck(acceptAccount?: string): Promise<HyperliquidCheck>;
  /** Stores a Hyperliquid API wallet's private key after checking it with the venue. */
  hyperliquidLink(secret: string): Promise<WalletStatus>;
  hyperliquidUnlink(): Promise<WalletStatus>;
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
  // paper and live strategies (run in Rust, only while Desk is open)
  /** Every run, newest first; stopped ones too. */
  strategyRuns(): Promise<StrategyRun[]>;
  /** A finished backtest's own strategy file on live candles, with a simulated account. Never places an order. */
  strategyPaper(backtestId: string): Promise<StrategyRun>;
  /** Real orders within `limits` (checked in Rust). Needs a paper run that is ready and an unlocked session. */
  strategyGoLive(paperId: string, limits: StrategyLimits): Promise<StrategyRun>;
  /** Paused runs. Live: settles an unconfirmed order and compares the venue's position first. */
  strategyResume(id: string): Promise<StrategyRun>;
  /** For good. A live position stays open. */
  strategyStop(id: string): Promise<StrategyRun>;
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
  /** Swaps a stored quote; the signed tx pays at most `fee.maxLamports` in priority fees. `refuseFreezable`: reject buys whose issuer can freeze accounts (code "token_unsafe"). Never auto-retry on "unknown". */
  spotSwap(quoteId: string, fee: PriorityFee, refuseFreezable: boolean, from?: OrderFrom): Promise<SentOrder>;
  /** Sent swaps whose outcome isn't journaled yet, looked up again. `recorded`: quote ids that now are; they are forgotten. */
  spotUnconfirmed(recorded: string[]): Promise<SwapCheck[]>;
  /** What the wallet can sell of `mint`, read from the chain. */
  spotBalance(mint: string): Promise<TokenBalance>;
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
    source = kind === "rust" ? local : (await import("./server")).serverSource(url, { local, onDown: (serverDown) => useMarket.setState({ serverDown }) });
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
