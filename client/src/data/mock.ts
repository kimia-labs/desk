import type {
  Book,
  Candle,
  Desk,
  ErrorDto,
  ErrorKind,
  Fill,
  Level,
  Market,
  NewsItem,
  OpenOrder,
  OrderRequest,
  OrderResult,
  OrderSide,
  Position,
  SecurityMode,
  StreamEvent,
  Ticker,
  Trade,
  Venue,
  VenueAccount,
  WalletInfo,
  WalletStatus,
} from "@/model";
import { VENUE_LABEL } from "@/model";
import { BREAKING_HEADLINES, COLLATERAL, EVENTS, MARKETS, NEWS_SEED, POSITION_SEEDS, seedPrice } from "@/mock/catalog";
import { walkBook } from "@/widgets/order-ticket/preTrade/check";
import { TAKER_FEE, estLiq, findReducible, groupOf, maintMarginOf, marginFor, sideLadder } from "@/lib/trading";
import type { OrderKind, TpSl } from "@/model";
import type { AlgoKind, AlgoState, EquityPoint, FundingRate, LossLimit, OrderOutcome, PairLeg, PairState, SwapCheck, Transfer, VenueFlows } from "@/gen";
import { mockBacktests } from "./mockBacktest";
import { mockStrategies, pauseMockLive, stopMockLive } from "./mockStrategies";
import { SOL_RESERVE } from "@/lib/spotTrade";
import { swapSide } from "@/store/journal";
import { mockSpotPro, stopMockSpotPro } from "./mockSpotPro";
import { mockPanic } from "./mockPanic";
import { mockCg, setCgState } from "./mockCg";
import { orderLog } from "./mockOrderLog";
import { sends } from "./mockSend";
import { transfers } from "./mockTransfers";
import { heldTokens, quoteOf, quotedMoney } from "./mockCg/spot";
import { mockVenue, type MockHeld } from "./mockVenue";
import { overview } from "./mockCg/tokens";
import { toErrorDto, type DataSource, type DevOrderState, type DevVenueState, type Interval } from "./source";

// In-browser stand-in for the Rust backend: same commands, same stream events, fake venues.

const VENUES: Venue[] = ["pacifica", "phoenix", "hyperliquid", "jupiter_predict"];
const TICK_MS = 1000;
const FIRST_DATA_MS = 900;
const NEWS_EVERY_TICKS = 45;
const BOOK_LEVELS = 50;
const HISTORY_BARS = 500;
const INTERVAL_S: Record<Interval, number> = { "1s": 1, "1m": 60, "3m": 180, "5m": 300, "15m": 900, "30m": 1800, "1h": 3600, "4h": 14_400, "1d": 86_400 };
const BASE58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const PUBKEY_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

/** Perp fills of orders sent this session, newest first. */
const sentFills: Fill[] = [];
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const fail = (kind: ErrorKind, message: string): never => {
  throw { kind, message } satisfies ErrorDto;
};
/** Same shape as the Rust trait default for venues without the feature. */
const unsupported = (what: string): never => {
  throw { kind: "rejected", code: "unsupported", message: `${what} not supported on this venue` } satisfies ErrorDto;
};
const randomBase58 = (n: number) => Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => BASE58[b % BASE58.length]).join("");

// ---- persisted mock wallet / security (Rust keeps these in Keychain / its store) ----

const load = <T>(key: string, fallback: T): T => {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "") as T;
  } catch {
    return fallback;
  }
};
type MockWallet = Omit<WalletStatus, "storage" | "passwordSet" | "touchId" | "wallets">;
let wallet = load<MockWallet>("mock:wallet", { kind: "none" });
type MockEntry = Pick<WalletInfo, "id" | "name" | "needsBackup"> & { wallet: MockWallet };
/** Every wallet; the active one is `wallet`. Before several existed only `mock:wallet` was saved. */
let entries = load<MockEntry[]>("mock:wallets", []);
if (entries.length === 0 && (wallet.pubkey || wallet.saved)) entries = [{ id: "main", name: "Wallet 1", needsBackup: false, wallet }];
let activeId = load("mock:active", "main");
// mock only: the "encrypted file". Rust never stores the password.
let vault = load<{ password: string | null; touchId: boolean }>("mock:vault", { password: null, touchId: false });
const EMPTY_PASSWORD = "password can't be empty";
const statusOf = (w: MockWallet): WalletStatus => ({
  ...w,
  wallets: entries.map(({ wallet: e, ...info }) => ({
    ...info,
    pubkey: e.pubkey ?? e.saved ?? "",
    kind: e.savedKind ?? e.kind,
    active: info.id === activeId,
  })),
  storage: "file",
  passwordSet: vault.password !== null,
  touchId: vault.touchId,
});
const saveVault = (v: typeof vault) => {
  vault = v;
  localStorage.setItem("mock:vault", JSON.stringify(v));
};
/** Like Rust `ready_file`: the first wallet sets the password, later ones must match it. */
function readyVault(password: string, touchId: boolean) {
  if (vault.password === null) {
    if (!password) fail("signer", EMPTY_PASSWORD);
    saveVault({ password, touchId });
  } else if (password !== vault.password) {
    fail("signer", "wrong password");
  }
}
/** Touch ID (no password) only if it is on; else the password must match. */
function checkAuth(password?: string) {
  if (password === undefined) {
    if (!vault.touchId) fail("signer", "password required");
  } else if (password !== vault.password) {
    fail("signer", "wrong password");
  }
}
let approvalUntil = 0;
/** Like Rust: deposit / withdraw / venue setup need Touch ID, or a fresh confirmSensitive (single use). */
function requireApproval() {
  if (vault.touchId) return;
  const ok = Date.now() < approvalUntil;
  approvalUntil = 0;
  if (!ok) fail("signer", "password required");
}
const PHRASE_WORDS = ["abandon", "ability", "able", "about", "above", "absent", "absorb", "abstract", "absurd", "abuse", "access", "accident"];
let security = load<SecurityMode>("mock:security", { mode: "session", minutes: 30 });
// an old saved "window" pref reads as a session (the Rust side does the same)
if ((security.mode as string) === "window") security = { mode: "session", minutes: 30 };

// shortcut: idle lock is checked on sessionStatus, not by a timer
let session = { unlocked: false, lastActive: 0 };
const sessionLockListeners = new Set<() => void>();
function lockMockSession() {
  const was = session.unlocked;
  session = { unlocked: false, lastActive: 0 };
  if (was) sessionLockListeners.forEach((cb) => cb());
  if (was) pauseMockLive();
}
const setMockWallet = (w: MockWallet): WalletStatus => {
  wallet = w;
  entries = entries.map((e) => (e.id === activeId ? { ...e, wallet: w } : e));
  localStorage.setItem("mock:wallet", JSON.stringify(w));
  localStorage.setItem("mock:wallets", JSON.stringify(entries));
  localStorage.setItem("mock:active", JSON.stringify(activeId));
  return statusOf(w);
};

/** Like Rust: a name adds a wallet beside the others, without one it is the first. */
function addMockWallet(w: MockWallet, needsBackup: boolean, name?: string): WalletStatus {
  if (name !== undefined && !name.trim()) fail("rejected", "a wallet name has 1 to 32 characters");
  const twin = entries.find((e) => (e.wallet.pubkey ?? e.wallet.saved) === w.pubkey);
  if (twin) throw { kind: "rejected", code: "wallet_exists", message: `This wallet is already here as "${twin.name}"` } satisfies ErrorDto;
  requirePausedAlgos();
  const last = Math.max(1, ...entries.map((e) => Number(e.id.slice(1)) || 1));
  const id = entries.some((e) => e.id === "main") ? `w${last + 1}` : "main";
  entries = [...entries, { id, name: name?.trim() ?? "Wallet 1", needsBackup, wallet: w }];
  return activateMockWallet(id);
}
function activateMockWallet(id: string): WalletStatus {
  const next = entries.find((e) => e.id === id) ?? fail("rejected", "That wallet is no longer on this Mac");
  const { pubkey, saved, kind, savedKind, ...links } = next.wallet;
  if (id !== activeId) swapMockDesk(activeId, id);
  activeId = id;
  lockMockSession();
  return setMockWallet({ ...links, kind: savedKind ?? kind, pubkey: pubkey ?? saved });
}
function requirePausedAlgos() {
  const running = [...algos.values()].filter(isRunning).length;
  if (running) throw { kind: "rejected", code: "algos_running", message: `${running} running algo(s) trade with this wallet. Pause or cancel them first` } satisfies ErrorDto;
}

// ---- market state ----

type OpenPosition = Omit<Position, "mark" | "uPnl" | "equityUsd" | "liqPx">;

const venueState: Record<Venue, DevVenueState> = { pacifica: "live", phoenix: "live", hyperliquid: "live", jupiter_predict: "live", solana: "live" };
const tickers = new Map<string, Ticker>(MARKETS.map((m) => [m.id, initialTicker(m)]));
const books = new Map<string, Book>(MARKETS.map((m) => [m.id, buildBook(m, seedPrice(m))]));
let news: NewsItem[] = NEWS_SEED;
let positions: OpenPosition[] = POSITION_SEEDS.map((p) => ({ ...p }));
const collateral: Record<Venue, number> = { ...COLLATERAL };
/** What the linked mock account holds. */
const MOCK_HYPERLIQUID_USD = 2_500;
const MOCK_UPDATE = "0.2.0";
let mockVersion = "0.1.0";
const MOCK_APPROVAL_MS = 12_000;
let hyperliquidAskedAt = 0;
function linkMockHyperliquid() {
  collateral.hyperliquid = MOCK_HYPERLIQUID_USD;
  return setMockWallet({ ...wallet, hyperliquid: "0x7a3f0000000000000000000000000000000c91e4", hyperliquidPending: undefined });
}
/** The wallet's own SOL/USDC; deposits and withdrawals move funds between it and `collateral`. */
let unconfirmedSwaps: SwapCheck[] = [];
/** In the equity history: must not show as profit. */
const MOCK_DEPOSIT: Transfer = { kind: "deposit", usd: 400, asset: "USDC", amount: 400, at: Date.now() - 20 * 3_600_000, tx: null };
const walletFunds = { sol: 1.2345, usdc: 250.5 };
const results = new Map<string, OrderResult>();
let openOrders: OpenOrder[] = [];
/** What the wallets not in use hold. The first starts with the sample desk, added ones empty. */
type MockDesk = { positions: OpenPosition[]; orders: OpenOrder[]; collateral: Record<Venue, number>; funds: typeof walletFunds; algos: [string, MockAlgo][]; pairs: [string, PairState][]; fills: Fill[] };
const mockDesks = new Map<string, MockDesk>();
const NO_COLLATERAL: Record<Venue, number> = { pacifica: 0, phoenix: 0, hyperliquid: 0, jupiter_predict: 0, solana: 0 };
const sampleDesk = (id: string): MockDesk =>
  id === "main"
    ? { positions: POSITION_SEEDS.map((p) => ({ ...p })), orders: [], collateral: { ...COLLATERAL }, funds: { sol: 1.2345, usdc: 250.5 }, algos: [], pairs: [], fills: [] }
    : { positions: [], orders: [], collateral: { ...NO_COLLATERAL }, funds: { sol: 0.05, usdc: 40 }, algos: [], pairs: [], fills: [] };
function openMockDesk(id: string) {
  const d = mockDesks.get(id) ?? sampleDesk(id);
  positions = d.positions;
  openOrders = d.orders;
  Object.assign(collateral, d.collateral);
  Object.assign(walletFunds, d.funds);
  extras.open(id);
  algos.clear();
  d.algos.forEach(([k, a]) => algos.set(k, a));
  pairs.clear();
  d.pairs.forEach(([k, p]) => pairs.set(k, p));
  sentFills.splice(0, sentFills.length, ...d.fills);
}
function swapMockDesk(from: string, to: string) {
  mockDesks.set(from, { positions, orders: openOrders, collateral: { ...collateral }, funds: { ...walletFunds }, algos: [...algos], pairs: [...pairs], fills: [...sentFills] });
  openMockDesk(to);
}
/** Dev: every order ends in this state until set back to "none". */
let forcedOrder: DevOrderState = "none";
/** "every_other_rejected": flips per order, so one leg of a split fails and the other fills */
let rejectNext = false;
/** clientId → time until which orderStatus still answers "unknown" */
const unknownUntil = new Map<string, number>();
const UNKNOWN_FOR_MS = 12_000;
const RATE_LIMIT_MS = 5_000;
/** candles per `${marketId}|${interval}`, time in unix seconds */
const series = new Map<string, Candle[]>();

const marketOf = (venue: Venue, symbol: string) => MARKETS.find((m) => m.venue === venue && m.symbol === symbol);
const lastOf = (m: Market) => tickers.get(m.id)?.last ?? seedPrice(m);

function randomWalk(price: number, market: Market) {
  const vol = market.kind === "prediction" ? 0.006 : 0.0009;
  const next = price * (1 + (Math.random() - 0.5) * 2 * vol);
  if (market.kind === "prediction") return Math.min(0.99, Math.max(0.01, next));
  return Math.round(next / market.tick) * market.tick;
}

function initialTicker(market: Market): Ticker {
  const last = seedPrice(market);
  const isPerp = market.kind === "perp";
  return {
    marketId: market.id,
    last,
    mark: isPerp ? last : undefined,
    change24h: (Math.random() - 0.4) * (isPerp ? 0.06 : 0.12),
    // Jupiter sends no 24h volume (crates/model); OI is perps-only
    high24h: last * 1.021,
    low24h: last * 0.976,
    volume24h: market.kind !== "prediction" ? last * 1_000_000 * (1 + Math.random()) : undefined,
    openInterestUsd: isPerp ? last * 400_000 * (1 + Math.random()) : undefined,
    fundingLong: isPerp ? 0.0000125 * venueShape(market).funding : undefined,
    fundingShort: isPerp ? -0.0000125 * venueShape(market).funding : undefined,
    indexPrice: isPerp ? last : undefined,
    // like Rust: Pacifica settles hourly on the hour; Phoenix publishes no schedule
    nextFundingAt: market.venue === "pacifica" ? nextHour() : undefined,
    updatedAt: Date.now(),
  };
}

/** One coin on several venues: price against the first venue, resting size and funding, so the best venue changes with size and side. Hoisted: used at module init. */
function venueShape(market: Market) {
  if (market.venue === "phoenix") return { skewBps: 1, depth: 0.5, funding: -1 };
  if (market.venue === "hyperliquid") return { skewBps: -1, depth: 2, funding: 2 };
  return { skewBps: 0, depth: 1, funding: 1 };
}

/** A coin's venues follow its first venue, or their prices would walk apart for good. */
function followPrice(market: Market): number | undefined {
  const lead = market.kind === "perp" ? MARKETS.find((m) => m.kind === "perp" && m.symbol === market.symbol) : undefined;
  if (!lead || lead === market || venueState[lead.venue] !== "live") return undefined;
  const bps = venueShape(market).skewBps + (Math.random() - 0.5) * 2;
  return Math.round((lastOf(lead) * (1 + bps / 10_000)) / market.tick) * market.tick;
}

// hoisted: initialTicker runs at module init, above this line
function nextHour() {
  return (Math.floor(Date.now() / 3_600_000) + 1) * 3_600_000;
}

function nextTicker(prev: Ticker, market: Market): Ticker {
  const last = followPrice(market) ?? randomWalk(prev.last, market);
  const open = prev.last / (1 + prev.change24h);
  return {
    ...prev,
    last,
    mark: prev.mark === undefined ? undefined : last,
    change24h: last / open - 1,
    high24h: prev.high24h === undefined ? undefined : Math.max(prev.high24h, last),
    low24h: prev.low24h === undefined ? undefined : Math.min(prev.low24h, last),
    volume24h: prev.volume24h === undefined ? undefined : prev.volume24h * (1 + Math.random() * 0.0005),
    fundingLong: prev.fundingLong !== undefined ? prev.fundingLong + (Math.random() - 0.5) * 1e-6 : undefined,
    fundingShort: prev.fundingShort !== undefined ? -(prev.fundingLong ?? 0) : undefined,
    indexPrice: prev.indexPrice === undefined ? undefined : last * (1 + (Math.random() - 0.5) * 0.0004),
    nextFundingAt: prev.nextFundingAt === undefined ? undefined : nextHour(),
    updatedAt: Date.now(),
  };
}

function buildBook(market: Market, mid: number): Book {
  const isPrediction = market.kind === "prediction";
  const step = isPrediction ? 0.01 : market.tick * Math.max(1, Math.round((mid * 0.0001) / market.tick));
  const level = (i: number, isAsk: boolean): Level => {
    const raw = isAsk ? mid + step * (i + 1) : mid - step * (i + 1);
    const price = isPrediction ? Math.round(raw * 100) / 100 : Math.round(raw / market.tick) * market.tick;
    const baseSize = isPrediction ? 400 : (5000 * venueShape(market).depth) / mid;
    return { price, size: baseSize * (0.3 + Math.random() * 2) * (1 + i * 0.08), venue: market.venue };
  };
  const levels = Array.from({ length: BOOK_LEVELS }, (_, i) => i);
  return {
    asks: levels.map((i) => level(i, true)).filter((l) => !isPrediction || l.price < 1),
    bids: levels.map((i) => level(i, false)).filter((l) => l.price > 0),
    updatedAt: Date.now(),
  };
}

/** Rust merges per symbol across venues: one book, levels tagged by venue, best first. */
function mergedBook(symbol: string): Book {
  const parts = MARKETS.filter((m) => m.kind === "perp" && m.symbol === symbol && venueState[m.venue] === "live").map((m) => books.get(m.id)!);
  return {
    bids: parts.flatMap((b) => b.bids).sort((a, b) => b.price - a.price),
    asks: parts.flatMap((b) => b.asks).sort((a, b) => a.price - b.price),
    updatedAt: Date.now(),
  };
}

// ---- candles ----

function stepBack(market: Market, value: number, intervalS: number) {
  const noise = (Math.random() - 0.5) * 2 * Math.sqrt(intervalS / 60);
  if (market.kind === "prediction") return Math.min(0.99, Math.max(0.01, value + Math.max(-0.03, Math.min(0.03, noise * 0.0015))));
  return value * (1 + noise * 0.0008);
}

function barVolume(market: Market, intervalS: number) {
  const daily = tickers.get(market.id)?.volume24h ?? 1_000_000;
  return market.kind === "prediction" ? 0 : daily * (intervalS / 86_400) * (0.4 + Math.random() * 1.2);
}

/** Random walk backward from the live price so the newest close matches the ticker. */
function getSeries(market: Market, interval: Interval) {
  const key = `${market.id}|${interval}`;
  let bars = series.get(key);
  if (bars) return bars;
  const s = INTERVAL_S[interval];
  bars = [];
  let close = lastOf(market);
  let time = Math.floor(Date.now() / 1000 / s) * s;
  for (let i = 0; i < HISTORY_BARS; i++, time -= s) {
    const open = stepBack(market, close, s);
    const wick = Math.abs(open - close) * Math.random() + Math.abs(close) * 0.0004;
    bars.push({ time, open, close, high: Math.max(open, close) + wick, low: Math.min(open, close) - wick, volume: barVolume(market, s) });
    close = open;
  }
  bars.reverse();
  series.set(key, bars);
  return bars;
}

/** Same bucket → move close/high/low; new bucket → append a bar opening at the last close. */
function formingBar(market: Market, interval: Interval, bars: Candle[]): Candle {
  const s = INTERVAL_S[interval];
  const value = lastOf(market);
  const bucket = Math.floor(Date.now() / 1000 / s) * s;
  const last = bars[bars.length - 1];
  if (last.time === bucket) {
    last.close = value;
    last.high = Math.max(last.high, value);
    last.low = Math.min(last.low, value);
    last.volume += barVolume(market, s) / 60;
    return { ...last };
  }
  const bar = { time: bucket, open: last.close, high: Math.max(last.close, value), low: Math.min(last.close, value), close: value, volume: 0 };
  bars.push(bar);
  return { ...bar };
}

// ---- account ----

function markOf(p: OpenPosition): number {
  const m = marketOf(p.venue, p.symbol);
  const last = m ? lastOf(m) : p.entry;
  return p.side === "no" ? 1 - last : last;
}

function valuePosition(p: OpenPosition): Position {
  const mark = markOf(p);
  const direction = p.side === "short" ? -1 : 1;
  const uPnl = (mark - p.entry) * p.size * direction;
  const equityUsd = p.kind === "prediction" ? mark * p.size : p.margin + uPnl;
  return { ...p, marginMode: p.marginMode ?? (p.kind === "perp" ? "cross" : undefined), mark, uPnl, equityUsd, takeProfit: legPrice(p, "take_profit"), stopLoss: legPrice(p, "stop") };
}

const STATUS: Record<DevVenueState, VenueAccount["status"]> = { live: "ok", frozen: "stale", error: "disconnected" };

function buildAccount(venue: Venue): VenueAccount {
  const valued = positions.filter((p) => p.venue === venue).map(valuePosition);
  const uPnl = valued.reduce((sum, p) => sum + p.uPnl, 0);
  const marginUsedUsd = valued.reduce((sum, p) => sum + p.margin, 0);
  const predictionValue = valued.filter((p) => p.kind === "prediction").reduce((sum, p) => sum + p.equityUsd, 0);
  const collateralUsd = collateral[venue];
  const isLinked = venue === "hyperliquid" && !!wallet.hyperliquid;
  const inPool = valued.filter((p) => groupOf(p.symbol) !== "").reduce((sum, p) => sum + p.equityUsd, 0);
  const pools = isLinked ? [{ group: "xyz", equityUsd: extras.poolCash() + inPool, availableUsd: extras.poolCash() }] : undefined;
  const equityUsd = venue === "jupiter_predict" ? collateralUsd + predictionValue : collateralUsd + marginUsedUsd + uPnl + (pools ? extras.poolCash() : 0);
  const account: VenueAccount = {
    venue,
    status: venue === "hyperliquid" && !wallet.hyperliquid ? "needs_key" : STATUS[venueState[venue]],
    equityUsd,
    uPnl,
    positions: valued,
    openOrders: openOrders.filter((o) => o.venue === venue),
    collateralUsd,
    availableUsd: collateralUsd,
    marginUsedUsd,
    pools,
    balances: isLinked ? extras.balances((symbol) => lastOf(marketOf(venue, symbol)!), { HYPE: "@107" }) : undefined,
    twaps: extras.twaps(venue),
  };
  // like the venues: a cross position's liquidation price hangs on the whole account, an isolated one's on its own margin
  const maintOf = (symbol: string) => maintMarginOf(marketOf(venue, symbol));
  const liqPx = (p: Position) => (p.kind === "perp" ? (estLiq({ account: { ...account, status: "ok" }, maintOf, symbol: p.symbol, side: "long", size: 0, price: p.mark }) ?? undefined) : undefined);
  return { ...account, positions: valued.map((p) => ({ ...p, liqPx: liqPx(p) })) };
}

function buildDesk(): Desk {
  const venues = VENUES.map(buildAccount);
  return {
    totalEquityUsd: venues.reduce((sum, v) => sum + v.equityUsd, 0),
    uPnl: venues.reduce((sum, v) => sum + v.uPnl, 0),
    venues,
  };
}

const requireSigner = () => {
  if (wallet.kind === "none") fail("auth", "No wallet connected");
  if (wallet.kind === "watch_only") fail("signer", "Watch-only wallet can't sign");
};

// ---- orders ----

/** Leverage set per market on the account; Phoenix has no such setting and uses the market's max. */
const leverages = new Map<string, number>();
// like Phoenix: an isolated order with no leverage puts up its full value
const leverageOn = (market: Market) => leverages.get(market.id) ?? (market.venue === "phoenix" ? (extras.modeOf(market) === "isolated" ? 1 : market.maxLeverage) : undefined) ?? Math.min(10, market.maxLeverage ?? 10);
/** Each builder exchange has its own money. */
const cashOf = (market: Market) => (extras.isPool(market) ? extras.poolCash() : collateral[market.venue]);
const addCash = (market: Market, usd: number) => (extras.isPool(market) ? extras.addPoolCash(usd) : void (collateral[market.venue] += usd));

function fillPerp(market: Market, req: OrderRequest, result: OrderResult): OrderResult {
  const buy = req.side === "buy";
  const book = books.get(market.id);
  const top = (buy ? book?.asks[0]?.price : book?.bids[0]?.price) ?? lastOf(market);
  const value = Number(req.size.value);
  const size = req.size.unit === "base" ? value : value / top;
  const price = walkBook((buy ? book?.asks : book?.bids) ?? [], size) ?? top;
  const side = buy ? "long" : "short";
  if (req.reduceOnly) {
    const index = findReducible(positions.map(valuePosition), market, side);
    if (index < 0) fail("rejected", "No position to reduce");
    const p = positions[index];
    const closed = Math.min(size, p.size);
    const direction = p.side === "short" ? -1 : 1;
    const realized = (price - p.entry) * closed * direction - price * closed * TAKER_FEE;
    const releasedMargin = (p.margin * closed) / p.size;
    addCash(market, releasedMargin + realized);
    if (p.size - closed <= 0) dropLegs(p);
    positions =p.size - closed <= 0 ? positions.filter((_, i) => i !== index) : positions.map((q, i) => (i === index ? { ...q, size: q.size - closed, margin: q.margin - releasedMargin } : q));
    return { ...result, filledSize: closed, avgPrice: price };
  }
  if (req.leverage && market.venue !== "phoenix") leverages.set(market.id, req.leverage);
  const marginMode = extras.modeOf(market);
  const leverage = (marginMode === "isolated" && req.leverage) || leverageOn(market);
  const margin = marginFor(price * size, leverage);
  const cost = margin + price * size * TAKER_FEE;
  if (cost > cashOf(market)) fail("rejected", "Insufficient margin");
  addCash(market, -cost);
  addPosition({ venue: market.venue, kind: "perp", symbol: market.symbol, side, size, entry: price, margin, marginMode });
  return { ...result, filledSize: size, avgPrice: price };
}

/** Same fee model as Rust `fees()`: Jupiter 2% + Polymarket rate·p·(1−p), per contract. */
const MOCK_VENUE_RATE = 0.01;
const predictFees = (p: number) => ({ protocol: 0.02 * p, venue: MOCK_VENUE_RATE * p * (1 - p) });
const allInPrice = (p: number) => p + predictFees(p).protocol + predictFees(p).venue;

function fillPrediction(market: Market, req: OrderRequest, result: OrderResult): OrderResult {
  const outcome = req.outcome;
  if (outcome !== "yes" && outcome !== "no") return fail("rejected", "Pick Yes or No");
  const price = outcome === "yes" ? lastOf(market) : 1 - lastOf(market);
  const value = Number(req.size.value);
  if (req.side === "sell") {
    const index = positions.findIndex((p) => p.venue === market.venue && p.symbol === market.symbol && p.side === outcome);
    if (index < 0) fail("rejected", "No shares to sell");
    const p = positions[index];
    const shares = Math.min(req.size.unit === "base" ? value : value / price, p.size);
    collateral[market.venue] += shares * (2 * price - allInPrice(price));
    positions = p.size - shares <= 0 ? positions.filter((_, i) => i !== index) : positions.map((q, i) => (i === index ? { ...q, size: q.size - shares } : q));
    return { ...result, filledSize: shares, avgPrice: price };
  }
  // Fees come out of the deposit (like Jupiter): $10 buys $10 / all-in price contracts.
  const cost = req.size.unit === "usd" ? value : value * allInPrice(price);
  if (cost > collateral[market.venue] + 1e-9) fail("rejected", "Insufficient balance");
  collateral[market.venue] -= cost;
  const shares = cost / allInPrice(price);
  addPosition({ venue: market.venue, kind: "prediction", symbol: market.symbol, side: outcome, size: shares, entry: price, margin: 0 });
  return { ...result, filledSize: shares, avgPrice: price };
}

/** Venues keep one position per market and side: a new fill merges at the size-weighted entry. */
function addPosition(fill: OpenPosition) {
  const same = (p: OpenPosition) => p.venue === fill.venue && p.symbol === fill.symbol && p.side === fill.side;
  const held = positions.find(same);
  if (!held) {
    positions = [...positions, fill];
    return;
  }
  const size = held.size + fill.size;
  const entry = (held.entry * held.size + fill.entry * fill.size) / size;
  positions = positions.map((p) => (same(p) ? { ...p, size, entry, margin: p.margin + fill.margin } : p));
}

// ---- TP/SL legs: trigger rows in openOrders, mirrored onto the position ----

type Leg = "take_profit" | "stop";

const legOf = (o: OpenOrder): Leg | undefined => {
  if (!o.reduceOnly) return;
  if (o.orderType.startsWith("take_profit")) return "take_profit";
  if (o.orderType.startsWith("stop")) return "stop";
};
const onPosition = (o: OpenOrder, p: OpenPosition) => o.venue === p.venue && o.symbol === p.symbol;
const legPrice = (p: OpenPosition, leg: Leg) => openOrders.find((o) => onPosition(o, p) && legOf(o) === leg)?.triggerPrice;

/** Closes the whole position when triggered: reduce side, position size. */
function legRow(p: OpenPosition, leg: Leg, tpsl: TpSl): OpenOrder {
  const limit = tpsl.limitPrice == null ? undefined : Number(tpsl.limitPrice);
  return {
    venue: p.venue,
    symbol: p.symbol,
    side: p.side === "long" ? "sell" : "buy",
    price: limit,
    size: p.size,
    status: "open",
    orderType: limit === undefined ? `${leg}_market` : `${leg}_limit`,
    triggerPrice: Number(tpsl.triggerPrice),
    reduceOnly: true,
    venueOrderId: randomBase58(10),
    createdAt: Date.now(),
  };
}

/** Replaces the given legs; a missing leg stays as is. */
function setLegs(p: OpenPosition, takeProfit?: TpSl | null, stopLoss?: TpSl | null) {
  const legs = [takeProfit && legRow(p, "take_profit", takeProfit), stopLoss && legRow(p, "stop", stopLoss)].filter((o): o is OpenOrder => !!o);
  const replaced = new Set(legs.map(legOf));
  openOrders = [...openOrders.filter((o) => !(onPosition(o, p) && replaced.has(legOf(o)))), ...legs];
}

function dropLegs(p: OpenPosition) {
  openOrders = openOrders.filter((o) => !(onPosition(o, p) && legOf(o)));
}

/** Venues attach the ticket's TP/SL to the position the order opened. */
function attachLegs(market: Market, req: OrderRequest) {
  if (market.kind !== "perp" || req.reduceOnly || (!req.takeProfit && !req.stopLoss)) return;
  const side = req.side === "buy" ? "long" : "short";
  const held = positions.find((p) => p.venue === market.venue && p.symbol === market.symbol && p.side === side);
  if (held) setLegs(held, req.takeProfit, req.stopLoss);
}

const fill = (market: Market, req: OrderRequest, base: OrderResult) =>
  market.kind === "prediction" ? fillPrediction(market, req, base) : market.kind === "spot" ? extras.fillSpot(market, req, base, lastOf(market)) : fillPerp(market, req, base);

function restingShape(kind: OrderKind): Pick<OpenOrder, "orderType" | "price" | "triggerPrice"> {
  if (kind.type === "limit") return { orderType: "limit", price: Number(kind.price) };
  if (kind.type === "market") return { orderType: "market" };
  const limit = kind.limitPrice == null ? undefined : Number(kind.limitPrice);
  return { orderType: limit === undefined ? "stop_market" : "stop_limit", price: limit, triggerPrice: Number(kind.triggerPrice) };
}

function toOpenOrder(market: Market, req: OrderRequest, result: OrderResult): OpenOrder {
  const value = Number(req.size.value);
  return {
    venue: market.venue,
    symbol: req.symbol,
    side: req.side,
    outcome: req.outcome ?? undefined,
    ...restingShape(req.kind),
    // remaining in base units / shares
    size: req.size.unit === "base" ? value : value / lastOf(market),
    status: result.status,
    reduceOnly: req.reduceOnly,
    terms: { postOnly: req.kind.type === "limit" && req.kind.tif === "post_only", takeProfit: req.takeProfit, stopLoss: req.stopLoss },
    venueOrderId: result.venueOrderId ?? randomBase58(10),
    clientId: req.clientId,
    createdAt: Date.now(),
  };
}

const extras = mockVenue({
  market: (venue, symbol) => marketOf(venue, symbol) ?? fail("rejected", "Unknown market"),
  last: (market) => lastOf(market),
  held: (market) => positions.find((p) => p.venue === market.venue && p.symbol === market.symbol) as MockHeld | undefined,
  addMargin(held, usd) {
    addCash(marketOf(held.venue, held.symbol)!, -usd);
    positions = positions.map((p) => (p === (held as OpenPosition) ? { ...p, margin: p.margin + usd } : p));
  },
  cash: (market) => cashOf(market),
  fill: (market, req) => fill(market, req, { clientId: req.clientId, venueOrderId: randomBase58(10), status: "filled", filledSize: 0, avgPrice: null, txSignature: null, message: null }),
  requireSigner: () => requireSigner(),
  requireUnderLossLimit: () => requireUnderLossLimit(),
});
extras.open(activeId);

// ---- algos: stepped by the stream tick; each child fills at the top of the book ----

type MockAlgo = { state: AlgoState; total: number; nextAt: number };
const algos = new Map<string, MockAlgo>();
const CHASE_FILL_MS = { min: 3_000, max: 8_000 };
const IRREGULAR = { low: 0.5, high: 1.5 };
const SIZE_DECIMALS = 6;
const between = (lo: number, hi: number) => lo + Math.random() * (hi - lo);

const isRunning = (a: MockAlgo) => a.state.status === "running";
const slicesOf = (k: AlgoKind) => (k.type === "twap" || k.type === "chase_twap" ? k.schedule.slices : 1);

/** First fire: schedules start at once; a chase rests a while before it fills. */
const firstFireMs = (k: AlgoKind) => (k.type === "chase" ? between(CHASE_FILL_MS.min, CHASE_FILL_MS.max) : 0);

function nextGapMs(k: AlgoKind) {
  if (k.type !== "twap" && k.type !== "chase_twap") return 0;
  const interval = (k.schedule.durationSecs / k.schedule.slices) * 1000;
  const jitter = k.schedule.jitterPct / 100;
  return interval * (1 + between(-jitter, jitter));
}

/** Even (or randomly scaled) share of what's left; the last slice takes everything. */
function sliceSize(a: MockAlgo) {
  const k = a.state.spec.kind;
  const remaining = a.total - Number(a.state.filled);
  const left = slicesOf(k) - a.state.slicesDone;
  if (left <= 1) return remaining;
  const irregular = "schedule" in k && k.schedule.irregular;
  return Math.min(remaining, (remaining / left) * (irregular ? between(IRREGULAR.low, IRREGULAR.high) : 1));
}

const updateAlgo = (a: MockAlgo, patch: Partial<AlgoState>) => {
  a.state = { ...a.state, ...patch, updatedAt: Date.now() };
};

function fillChild(a: MockAlgo, market: Market, size: number) {
  const { spec } = a.state;
  const req: OrderRequest = {
    clientId: crypto.randomUUID(),
    symbol: spec.symbol,
    side: spec.side,
    kind: { type: "market" },
    size: { unit: "base", value: size.toFixed(SIZE_DECIMALS) },
    reduceOnly: spec.reduceOnly,
  };
  const base: OrderResult = { clientId: req.clientId, venueOrderId: randomBase58(10), status: "filled", filledSize: 0, avgPrice: null, txSignature: null, message: null };
  const result = fill(market, req, base);
  const before = Number(a.state.filled);
  const filled = before + result.filledSize;
  const avgPrice = ((a.state.avgPrice ?? 0) * before + (result.avgPrice ?? 0) * result.filledSize) / filled;
  const lots = spec.kind.type === "swarm" ? spec.kind.lots : 1;
  updateAlgo(a, { filled: filled.toFixed(SIZE_DECIMALS), avgPrice, childOrders: a.state.childOrders + lots, slicesDone: a.state.slicesDone + 1 });
}

/** Scale Side: one fixed ladder of resting limits, then done (mock never fills limits). */
function restLadder(a: MockAlgo, market: Market) {
  const { spec } = a.state;
  if (spec.kind.type !== "scale_side") return;
  const book = books.get(market.id);
  const quote = (spec.side === "buy" ? book?.bids[0]?.price : book?.asks[0]?.price) ?? lastOf(market);
  const { orders, offsetBps, rangeBps, priceCurve, sizeCurve, postOnly } = spec.kind;
  const rungs = sideLadder({ side: spec.side, quote, orders, offsetBps, rangeBps, priceCurve, sizeCurve, size: a.total, tick: market.tick, lot: market.lot ?? 10 ** -SIZE_DECIMALS });
  for (const rung of rungs) {
    const req: OrderRequest = {
      clientId: crypto.randomUUID(),
      symbol: spec.symbol,
      side: spec.side,
      kind: { type: "limit", price: String(rung.price), tif: postOnly ? "post_only" : "gtc" },
      size: { unit: "base", value: String(rung.size) },
      reduceOnly: spec.reduceOnly,
    };
    openOrders = [...openOrders, toOpenOrder(market, req, { clientId: req.clientId, venueOrderId: null, status: "open", filledSize: 0, avgPrice: null, txSignature: null, message: null })];
  }
  updateAlgo(a, { status: "done", childOrders: orders, slicesDone: orders, message: `${orders} orders resting` });
}

function stepAlgo(a: MockAlgo, now: number) {
  if (!isRunning(a) || now < a.nextAt) return;
  const market = marketOf(a.state.spec.venue, a.state.spec.symbol);
  if (!market) return updateAlgo(a, { status: "failed", message: "Unknown market" });
  if (a.state.spec.kind.type === "scale_side") return restLadder(a, market);
  if (a.state.spec.kind.type === "trail") return stepTrail(a, market, a.state.spec.kind.distanceBps);
  try {
    fillChild(a, market, sliceSize(a));
  } catch (e) {
    return updateAlgo(a, { status: "failed", message: toErrorDto(e).message });
  }
  const finished = a.state.slicesDone >= slicesOf(a.state.spec.kind) || Number(a.state.filled) >= a.total;
  if (finished) updateAlgo(a, { status: "done" });
  else a.nextAt = now + nextGapMs(a.state.spec.kind);
}

// ---- daily loss limit and alerts ----

/** shortcut: the mock always lost this much today; a real day comes from Rust. */
const MOCK_DAY_PNL = -240;
const DAY_MS = 86_400_000;
let lossLimitUsd: number | null = null;
let flattenAtLimit = false;
let telegramChat: string | null = null;
let telegramCommands = false;

const notices: string[] = [];
const noticeListeners = new Set<() => void>();
function tellMock(text: string) {
  notices.push(text);
  noticeListeners.forEach((cb) => cb());
}

/** Panic: trailing stops go on, they only protect. */
function stopAlgos() {
  for (const a of algos.values()) {
    if (a.state.spec.kind.type !== "trail" && ["running", "paused"].includes(a.state.status)) updateAlgo(a, { status: "cancelled" });
  }
}

const mockLossLimit = (): LossLimit => ({
  limitUsd: lossLimitUsd,
  pnlUsd: lossLimitUsd === null ? 0 : MOCK_DAY_PNL,
  locked: lossLimitUsd !== null && MOCK_DAY_PNL <= -lossLimitUsd,
  resetsAt: (Math.floor(Date.now() / DAY_MS) + 1) * DAY_MS,
  unread: [],
  flatten: flattenAtLimit,
  unreadable: false,
});

function requireUnderLossLimit() {
  if (mockLossLimit().locked) throw { kind: "rejected", code: "loss_limit", message: `daily loss limit of $${lossLimitUsd} reached: only closing trades until 00:00 UTC` } satisfies ErrorDto;
}

const trailedPosition = ({ venue, symbol, side }: AlgoState["spec"]) =>
  positions.find((p) => p.venue === venue && p.symbol === symbol && p.side === (side === "sell" ? "long" : "short"));

/** Trail: the position's stop follows the best price, only ever tighter; done when the position is gone. */
function stepTrail(a: MockAlgo, market: Market, distanceBps: number) {
  const isLong = a.state.spec.side === "sell";
  const held = trailedPosition(a.state.spec);
  if (!held) return updateAlgo(a, { status: "done", message: "position closed" });
  const last = lastOf(market);
  const stopFor = (best: number) => best * (1 + ((isLong ? -1 : 1) * distanceBps) / 10_000);
  const beyond = (x: number, y: number) => (isLong ? x > y : x < y);
  const anchor = Number(a.state.anchor ?? last);
  // like Rust: a price that already passed the stop starts the trail over
  const best = beyond(anchor, last) && beyond(last, stopFor(anchor)) ? anchor : last;
  const want = stopFor(best);
  const stop = legPrice(held, "stop");
  updateAlgo(a, { anchor: String(best) });
  if (stop !== undefined && !beyond(want, stop)) return updateAlgo(a, { message: `stop at ${stop}` });
  const triggerPrice = want.toFixed(market.decimals);
  setLegs(held, undefined, { triggerPrice, limitPrice: null });
  updateAlgo(a, { stop: triggerPrice, message: `stop at ${triggerPrice}` });
}

const LOCKED_NOTE = "Desk is locked: waiting for you to unlock";

/** Like Rust: a locked Desk signs nothing, so algos wait and stops stay where they are. */
function stepAlgos(now: number) {
  const isLocked = security.mode === "session" && !session.unlocked;
  for (const a of algos.values()) {
    if (!isRunning(a)) continue;
    if (isLocked) updateAlgo(a, { message: LOCKED_NOTE });
    else {
      if (a.state.message === LOCKED_NOTE) updateAlgo(a, { message: null });
      stepAlgo(a, now);
    }
  }
}

const algoOf = (id: string) => algos.get(id) ?? fail("rejected", "No such algo");

const pairs = new Map<string, PairState>();

function putPair(p: PairState) {
  pairs.set(p.id, p);
  emit?.({ type: "pair", data: p });
  return p;
}

// ---- stream ----

let emit: ((e: StreamEvent) => void) | null = null;
let timer: ReturnType<typeof setInterval> | undefined;
let ticks = 0;

/** 0–3 prints near `last`; like Rust, only Pacifica flags liquidations */
function mockTrades(market: Market, last: number): Trade[] {
  return Array.from({ length: Math.floor(Math.random() * 4) }, () => ({
    price: Math.round((last * (1 + (Math.random() - 0.5) * 0.0004)) / market.tick) * market.tick,
    size: (2000 / last) * Math.random() * 3,
    side: Math.random() < 0.5 ? "buy" : "sell",
    time: Date.now(),
    liquidation: market.venue === "pacifica" && Math.random() < 0.02,
  }));
}

function tick() {
  ticks++;
  for (const market of MARKETS) {
    if (venueState[market.venue] !== "live") continue;
    const ticker = nextTicker(tickers.get(market.id)!, market);
    const book = buildBook(market, ticker.last);
    tickers.set(market.id, ticker);
    books.set(market.id, book);
    emit?.({ type: "ticker", data: ticker });
    emit?.({ type: "book", data: { marketId: market.id, book } });
    if (market.kind !== "prediction") emit?.({ type: "trades", data: { marketId: market.id, trades: mockTrades(market, ticker.last) } });
  }
  for (const symbol of new Set(MARKETS.filter((m) => m.kind === "perp").map((m) => m.symbol))) {
    emit?.({ type: "book", data: { marketId: `merged:${symbol}`, book: mergedBook(symbol) } });
  }
  for (const [key, bars] of series) {
    const [marketId, interval] = key.split("|") as [string, Interval];
    const market = MARKETS.find((m) => m.id === marketId)!;
    if (venueState[market.venue] !== "live") continue;
    emit?.({ type: "candle", data: { marketId, interval, candle: formingBar(market, interval, bars) } });
  }
  if (ticks % NEWS_EVERY_TICKS === 0) {
    const pick = BREAKING_HEADLINES[Math.floor(Math.random() * BREAKING_HEADLINES.length)];
    news = [{ ...pick, id: `live-${Date.now()}`, publishedAt: Date.now() }, ...news];
  }
  const now = Date.now();
  stepAlgos(now);
  extras.step(now);
  if (wallet.kind !== "none") emit?.({ type: "desk", data: buildDesk() });
}

function setVenue(venue: Venue, state: DevVenueState) {
  const was = venueState[venue];
  if (state === "error") {
    venueState[venue] = "error";
    emit?.({ type: "status", data: { venue, status: "disconnected" } });
    return;
  }
  if (state === "frozen") {
    venueState[venue] = "frozen";
    return;
  }
  // reconnect: an erroring venue takes a moment to come back
  setTimeout(
    () => {
      venueState[venue] = "live";
      emit?.({ type: "status", data: { venue, status: "ok" } });
    },
    was === "error" ? FIRST_DATA_MS : 0,
  );
}

const live = async (venue: Venue) => {
  await sleep(FIRST_DATA_MS);
  if (venueState[venue] === "error") fail("network", "Venue unreachable");
};

// a reload on an added wallet: the sample desk above is the first one's
if (activeId !== "main") openMockDesk(activeId);
if (wallet.hyperliquid) collateral.hyperliquid = MOCK_HYPERLIQUID_USD;

export const mockSource: DataSource = {
  kind: "mock",
  ...mockBacktests,
  ...mockStrategies,
  async strategyGoLive(paperId, limits) {
    requireSigner();
    requireUnderLossLimit();
    return mockStrategies.strategyGoLive(paperId, limits);
  },
  ...mockCg,
  ...mockSpotPro,
  ...extras.api,
  ...mockPanic(() => mockSource, { byItself: () => (stopMockSpotPro(), stopMockLive()), algos: stopAlgos }, tellMock),

  async markets(venue) {
    await live(venue);
    return MARKETS.filter((m) => m.venue === venue);
  },
  async tickers(venue) {
    await live(venue);
    return MARKETS.filter((m) => m.venue === venue).map((m) => tickers.get(m.id)!);
  },
  async events() {
    return EVENTS;
  },
  async book(venue, symbol) {
    const m = marketOf(venue, symbol) ?? fail("rejected", "Unknown market");
    return books.get(m.id)!;
  },
  async candles(venue, symbol, interval, from, to) {
    if (venue === "solana") return mockCg.poolCandles(overview(symbol).market.pool ?? "", interval, from, to);
    const m = marketOf(venue, symbol) ?? fail("rejected", "Unknown market");
    return getSeries(m, interval)
      .filter((b) => b.time >= from && b.time <= to)
      .map((b) => ({ ...b }));
  },
  async spotSwap(quoteId, fee, refuseFreezable) {
    requireSigner();
    const { usdc, sol } = quotedMoney(quoteId);
    const quote = quoteOf(quoteId);
    if (quote && swapSide(quote).side === "buy") requireUnderLossLimit();
    if (usdc > walletFunds.usdc) fail("rejected", "Not enough USDC in the wallet");
    if (sol > walletFunds.sol - SOL_RESERVE) fail("rejected", `Not enough SOL: Desk keeps ${SOL_RESERVE} SOL back for fees`);
    const result = await mockCg.spotSwap(quoteId, fee, refuseFreezable);
    walletFunds.usdc -= usdc;
    walletFunds.sol -= sol;
    if (forcedOrder === "unknown") {
      const sig = randomBase58(88);
      unconfirmedSwaps.push({ quote: quote!, sentAt: Date.now(), txSignature: sig, outcome: "filled", result: { ...result, txSignature: sig, latencyMs: null }, auto: false });
      fail("unknown", `${sig}: not confirmed in 90s`);
    }
    return result;
  },
  async spotUnconfirmed(recorded) {
    unconfirmedSwaps = unconfirmedSwaps.filter((s) => !recorded.includes(s.quote.quoteId));
    // the first minute it still waits
    return unconfirmedSwaps.map((s) => (Date.now() - s.sentAt < 60_000 ? { ...s, outcome: "pending", result: null } : s));
  },
  async walletTokens() {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    return heldTokens();
  },
  async fundingHistory(venue, symbol, from, to) {
    if (venue === "phoenix") fail("rejected", "funding history not available on this venue");
    if (!marketOf(venue, symbol)) fail("rejected", "Unknown market");
    const hour = 3_600_000;
    const out: FundingRate[] = [];
    for (let t = Math.ceil(from / hour) * hour; t <= Math.min(to, Date.now()); t += hour) {
      // Like real funding: mostly the base rate, with uneven stretches above and below it.
      const h = t / hour + symbol.length * 31;
      const drift = Math.sin(h / 19) + Math.sin(h / 7.3) * 0.7 + Math.sin(h / 41) * 0.8 + Math.sin(h * h) * 0.35;
      out.push({ time: t, rate: 0.0000125 + Math.sign(drift) * Math.max(0, Math.abs(drift) - 0.8) * 0.000018 });
    }
    return out;
  },
  async news() {
    return news;
  },
  async impliedVol(coin) {
    if (coin !== "BTC" && coin !== "ETH") fail("rejected", "Options data covers BTC and ETH only");
    const forward = coin === "BTC" ? 97_000 : 3_640;
    return [7, 30, 90, 180, 270].flatMap((days) => {
      const [, day, month, year] = new Date(Date.now() + days * 86_400_000).toUTCString().split(" ");
      return Array.from({ length: 17 }, (_, i) => {
        const x = 0.6 + i * 0.05;
        const smile = ((x - 1.05) ** 2 * 12) / Math.sqrt(days / 7);
        return { expiry: `${Number(day)}${month.toUpperCase()}${year.slice(2)}`, strike: x * forward, isCall: x >= 1, iv: 0.55 + smile, forward };
      });
    });
  },
  async calendar(from, to) {
    return EVENTS.filter((e) => e.endsAt >= from && e.endsAt <= to)
      .map((e) => ({ id: `resolution:${e.id}`, kind: "resolution" as const, title: e.title, symbols: [], at: e.endsAt, source: "Jupiter Predict" }))
      .sort((a, b) => a.at - b.at);
  },

  async account(venue) {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    return buildAccount(venue);
  },
  async desk() {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    return buildDesk();
  },
  async equityHistory(from, to) {
    if (wallet.kind === "none") return [];
    // shortcut: random walk back from today's equity, one point per 5 min over the last 3 days
    const now = buildDesk();
    const step = 5 * 60_000;
    const start = Math.max(from, Date.now() - 3 * 86_400_000);
    const out: EquityPoint[] = [];
    let k = 1;
    for (let t = Math.min(to, Date.now()); t >= start; t -= step) {
      k *= 1 + (Math.random() - 0.5) * 0.004;
      // Desk was closed for a while two days ago
      if (Date.now() - t > 40 * 3_600_000 && Date.now() - t < 50 * 3_600_000) continue;
      const venues = now.venues.map((v) => ({ venue: v.venue, equityUsd: v.equityUsd * k - (t < MOCK_DEPOSIT.at && v.venue === "pacifica" ? MOCK_DEPOSIT.usd : 0), uPnl: v.uPnl * k, at: t }));
      out.push({ time: t, totalEquityUsd: venues.reduce((s, v) => s + v.equityUsd, 0), uPnl: now.uPnl * k, venues });
    }
    return out.reverse();
  },
  async venueFlows(since) {
    const hour = 3_600_000;
    const funding = Array.from({ length: 72 }, (_, i) => ({ symbol: "SOL", payoutUsd: -0.03, positionSize: 1, at: Date.now() - i * hour })).filter((f) => f.at >= since);
    return VENUES.map((venue): VenueFlows => {
      if (venue === "jupiter_predict") return { venue, transfers: null, funding: null };
      return { venue, transfers: venue === "pacifica" && MOCK_DEPOSIT.at >= since ? [MOCK_DEPOSIT] : [], funding: venue === "pacifica" ? funding : [] };
    });
  },
  async tradeHistory() {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    const flows = await mockSource.venueFlows(0);
    const day = 86_400_000;
    return Promise.all(
      (["phoenix", "pacifica", "hyperliquid"] as const).map(async (venue) => {
        // a few closed trades over the last months, so the months and filters have something to show
        const old = Array.from({ length: venue === "hyperliquid" ? 0 : 40 }, (_, i): Fill => {
          const [size, price, isClose] = [1 + (i % 4), 140 + ((i * 7) % 23), i % 2 === 0];
          const pnlUsd = isClose ? ((i * 13) % 37) - 15 : 0;
          return { id: `old-${i}`, venue, symbol: i % 3 ? "SOL" : "BTC", side: isClose ? "sell" : "buy", price, size, feeUsd: price * size * TAKER_FEE, pnlUsd, at: Date.now() - (i + 1) * 3 * day };
        });
        const fills = [...(await mockSource.fills(venue)), ...old].sort((a, b) => b.at - a.at);
        const from = venue === "phoenix" ? Date.now() - 100 * day : 0;
        return { venue, fills, from, funding: flows.find((f) => f.venue === venue)?.funding ?? [], fundingFrom: from, problem: null };
      }),
    );
  },
  async fills(venue) {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    // mirrors Rust: these have a history source
    if (venue === "jupiter_predict" || venue === "solana") fail("other", "fills not supported on this venue");
    const now = Date.now();
    const own = sentFills.filter((f) => f.venue === venue);
    const seeded = positions
      .filter((p) => p.venue === venue && !own.some((f) => f.symbol === p.symbol))
      .map((p, i): Fill => ({
        id: `mock-fill-${i}`,
        venue,
        symbol: p.symbol,
        side: p.side === "long" ? "buy" : "sell",
        price: p.entry,
        size: p.size,
        feeUsd: p.entry * p.size * TAKER_FEE,
        pnlUsd: 0,
        at: now - (i + 1) * 3_600_000,
        txSig: venue === "phoenix" ? randomBase58(88) : undefined,
      }));
    return [...own, ...seeded];
  },

  // the real ones wrap the methods they record: see the end of the file
  orderLog: async () => [],
  ownTransfers: async () => [],
  venueTransfers: async () => [],
  sendPrepare: async () => unsupported("send"),
  sendApprove: async () => unsupported("send"),
  sendFunds: async () => unsupported("send"),
  async tradesCsvOpen() {
    fail("other", "Exporting trades needs the desktop app");
  },
  async placeOrder(venue, req) {
    const started = performance.now();
    await sleep(600 + Math.random() * 600);
    requireSigner();
    if (venueState[venue] === "error") fail("network", "Venue unreachable");
    const market = marketOf(venue, req.symbol) ?? fail("rejected", "Unknown market");
    if (!req.reduceOnly && !(req.outcome && req.side === "sell")) requireUnderLossLimit();
    if (venue === "hyperliquid" && !wallet.hyperliquid) fail("not_onboarded", "Link a Hyperliquid API wallet first");
    const forced = forcedOrder;
    if (forced === "every_other_rejected") rejectNext = !rejectNext;
    if (forced === "rejected" || (forced === "every_other_rejected" && rejectNext)) fail("rejected", "Price moved past your slippage limit");
    if (forced === "geo_blocked") fail("geo_blocked", "Not available in your region");
    if (forced === "not_onboarded") {
      fail("not_onboarded", venue === "phoenix" ? "Activate your Phoenix account first" : `Deposit to ${VENUE_LABEL[venue]} first`);
    }
    if (forced === "rate_limited") throw { kind: "rate_limited", message: `${VENUE_LABEL[venue]} is busy`, retryAfterMs: RATE_LIMIT_MS } satisfies ErrorDto;
    if (forced === "signer") fail("signer", "Touch ID cancelled");
    const base: OrderResult = {
      clientId: req.clientId,
      venueOrderId: randomBase58(10),
      status: "filled",
      filledSize: 0,
      avgPrice: null,
      txSignature: venue === "pacifica" ? null : randomBase58(88),
      message: null,
    };
    // a reduce-only order realizes PnL against the position it closes
    const closing = req.reduceOnly ? positions.find((p) => p.venue === venue && p.symbol === req.symbol && p.side === (req.side === "sell" ? "long" : "short")) : undefined;
    let result: OrderResult;
    if (forced === "pending") {
      result = { ...base, status: "pending" };
      openOrders = [...openOrders, toOpenOrder(market, req, result)];
    } else if (req.kind.type !== "market") {
      // ponytail: limits and stops rest forever; mock never matches or triggers them
      result = { ...base, status: "open" };
      openOrders = [...openOrders, toOpenOrder(market, req, result)];
    } else if (forced === "partially_filled") {
      // half fills now, the rest rests as an open order
      const half = { ...req, size: { ...req.size, value: String(Number(req.size.value) / 2) } };
      result = { ...fill(market, half, base), status: "partially_filled" };
      openOrders = [...openOrders, toOpenOrder(market, half, { ...result, status: "open" })];
    }
    // ponytail: mock walks the book; slippageBps isn't simulated
    else result = fill(market, req, base);
    // ponytail: a resting limit's TP/SL never attaches (mock never fills limits)
    if (result.filledSize > 0) attachLegs(market, req);
    results.set(req.clientId, result);
    if (result.filledSize > 0 && market.kind === "perp") {
      const price = result.avgPrice ?? 0;
      const feeUsd = price * result.filledSize * TAKER_FEE;
      const gross = closing ? (closing.side === "long" ? 1 : -1) * (price - closing.entry) * result.filledSize : 0;
      sentFills.unshift({
        id: crypto.randomUUID(),
        venue,
        symbol: req.symbol,
        side: req.side,
        price,
        size: result.filledSize,
        feeUsd,
        // like the venue: Pacifica's PnL is after the fee
        pnlUsd: closing && venue === "pacifica" ? gross - feeUsd : gross,
        at: Date.now(),
        orderId: result.venueOrderId ?? undefined,
        txSig: result.txSignature ?? undefined,
      });
    }
    // landed, but the confirmation "timed out": the UI must reconcile via orderStatus
    if (forced === "unknown") {
      unknownUntil.set(req.clientId, Date.now() + UNKNOWN_FOR_MS);
      fail("unknown", "No confirmation from the venue yet");
    }
    return { ...result, latencyMs: Math.round(performance.now() - started), feeUsd: null };
  },
  async cancelOrder(_venue, _symbol, venueOrderId) {
    await sleep(400);
    const order = openOrders.find((o) => o.venueOrderId === venueOrderId) ?? fail("rejected", "Order not found");
    if (order.status === "pending") fail("rejected", "Pending orders can't be cancelled");
    openOrders = openOrders.filter((o) => o !== order);
  },
  async moveOrder(venue, venueOrderId, _sizeLeft, req, from) {
    requireSigner();
    await mockSource.cancelOrder(venue, req.symbol, venueOrderId, from);
    try {
      return { result: await mockSource.placeOrder(venue, req, from) };
    } catch (e) {
      return { error: toErrorDto(e) };
    }
  },
  async setPositionTpsl(venue, symbol, side, takeProfit, stopLoss) {
    await sleep(400);
    requireSigner();
    if (venue === "jupiter_predict") unsupported("TP/SL");
    const held = positions.find((p) => p.venue === venue && p.symbol === symbol && p.side === side) ?? fail("rejected", "No open position");
    setLegs(held, takeProfit, stopLoss);
  },
  async leverage(venue, symbol) {
    const market = marketOf(venue, symbol);
    return venue === "phoenix" || !market ? null : leverageOn(market);
  },
  async cancelAll(venue, symbol) {
    await sleep(400);
    requireSigner();
    if (venue === "jupiter_predict") unsupported("cancel all");
    // like Phoenix: TP/SL legs stay (they guard positions); pending orders can't be cancelled
    const cancels = (o: OpenOrder) => o.venue === venue && (!symbol || o.symbol === symbol) && o.status !== "pending" && !legOf(o);
    const count = openOrders.filter(cancels).length;
    openOrders = openOrders.filter((o) => !cancels(o));
    return count + extras.dropTwaps(venue, symbol);
  },
  async orderStatus(_venue, clientId) {
    await sleep(500);
    if ((unknownUntil.get(clientId) ?? 0) > Date.now()) fail("unknown", "Still waiting for the venue");
    return results.get(clientId) ?? null;
  },
  async placeOrders(venue, reqs, from) {
    const outcomes: OrderOutcome[] = [];
    for (const req of reqs) {
      try {
        outcomes.push({ result: await mockSource.placeOrder(venue, req, from) });
      } catch (e) {
        outcomes.push({ error: toErrorDto(e) });
      }
    }
    return outcomes;
  },

  async algoStart(spec) {
    await sleep(400);
    requireSigner();
    if (spec.venue === "jupiter_predict") fail("rejected", "algos run on perp venues only");
    if (!spec.reduceOnly) requireUnderLossLimit();
    const total = Number(spec.size);
    if (!(total > 0)) fail("rejected", "size must be positive");
    if (spec.kind.type === "trail" && !trailedPosition(spec)) fail("rejected", `no open ${spec.symbol} position to protect`);
    const now = Date.now();
    const state: AlgoState = { id: crypto.randomUUID(), spec, status: "running", filled: "0", avgPrice: null, childOrders: 0, slicesDone: 0, ladder: [], startedAt: now, updatedAt: now };
    const a: MockAlgo = { state, total, nextAt: now + firstFireMs(spec.kind) };
    algos.set(state.id, a);
    stepAlgo(a, now);
    return a.state;
  },
  async algoPause(id) {
    const a = algoOf(id);
    if (!isRunning(a)) fail("rejected", "algo isn't running");
    updateAlgo(a, { status: "paused" });
  },
  async algoResume(id) {
    await sleep(300);
    requireSigner();
    const a = algoOf(id);
    if (a.state.status !== "paused") fail("rejected", "algo isn't paused");
    updateAlgo(a, { status: "running", message: null });
    a.nextAt = Date.now();
    // like Rust: the stop rests before the trail counts as running
    if (a.state.spec.kind.type === "trail") stepAlgo(a, a.nextAt);
    return a.state;
  },
  async algoCancel(id) {
    const a = algoOf(id);
    if (a.state.status !== "running" && a.state.status !== "paused") fail("rejected", "algo already ended");
    updateAlgo(a, { status: "cancelled" });
  },
  async algoList() {
    return [...algos.values()].map((a) => a.state);
  },

  async lossLimitGet() {
    return mockLossLimit();
  },
  async lossLimitSet(limitUsd, flatten) {
    if (mockLossLimit().locked) fail("rejected", "today's limit was reached; change it after 00:00 UTC");
    lossLimitUsd = limitUsd;
    flattenAtLimit = flatten;
    if (mockLossLimit().locked && flatten) {
      tellMock("Daily loss limit reached: only closing trades go through until 00:00 UTC. Desk closes everything now");
      void mockSource.panic("flatten").then(({ left }) => left.length === 0 && tellMock("Daily loss limit: everything is closed. Spot tokens were not sold"));
    }
    return mockLossLimit();
  },
  async noticesTake() {
    return notices.splice(0);
  },
  onNotice(cb) {
    noticeListeners.add(cb);
    return () => void noticeListeners.delete(cb);
  },
  async alertSend() {},
  async telegramGet() {
    return { chat: telegramChat, commands: telegramCommands };
  },
  async telegramConnect(token) {
    await sleep(400);
    if (!token.includes(":")) fail("rejected", "that doesn't look like a bot token");
    telegramChat = "@you";
    return { chat: telegramChat, commands: telegramCommands };
  },
  async telegramDisconnect() {
    [telegramChat, telegramCommands] = [null, false];
    return { chat: null, commands: false };
  },
  async telegramCommandsSet(on) {
    if (telegramChat === null) fail("rejected", "connect your bot first");
    telegramCommands = on;
    return { chat: telegramChat, commands: on };
  },
  onQuitRequested: () => () => {},
  async quit() {
    return [];
  },

  async pairOpen(spec) {
    requireSigner();
    requireUnderLossLimit();
    const [long, short] = [spec.long, spec.short].map((l) => marketOf(l.venue, l.symbol) ?? fail("rejected", `${l.venue} has no ${l.symbol}`));
    if (long.venue === short.venue) fail("rejected", "long and short must be on different venues");
    for (const m of [long, short]) {
      if (m.isolatedOnly) fail("rejected", `${VENUE_LABEL[m.venue]} ${m.symbol} is isolated-margin only`);
      if (spec.leverage < 1 || spec.leverage > (m.maxLeverage ?? 1)) fail("rejected", `leverage ${spec.leverage}x: ${VENUE_LABEL[m.venue]} allows 1–${m.maxLeverage}x`);
    }
    const now = Date.now();
    const leg = (l: typeof spec.long) => ({ venue: l.venue, symbol: l.symbol, size: "0", entry: null, fundingUsd: 0, fundingEstimated: l.venue === "phoenix" });
    const pair: PairState = { id: crypto.randomUUID(), long: leg(spec.long), short: leg(spec.short), leverage: spec.leverage, maxSlippageBps: spec.maxSlippageBps, autoClose: spec.autoClose, status: "opening", message: null, orders: 2, openedAt: now, updatedAt: now, fundingHour: now };
    putPair(pair);
    const send = (m: Market, side: OrderSide) =>
      mockSource
        .placeOrder(m.venue, { clientId: crypto.randomUUID(), symbol: m.symbol, side, kind: { type: "market", slippageBps: spec.maxSlippageBps }, size: { unit: "base", value: spec.size }, reduceOnly: false, leverage: spec.leverage })
        .then((r) => ({ size: r.filledSize, entry: r.avgPrice ?? null, error: null as string | null }), (e) => ({ size: 0, entry: null, error: toErrorDto(e).message }));
    const [a, b] = await Promise.all([send(long, "buy"), send(short, "sell")]);
    const filled = (l: PairLeg, r: typeof a) => ({ ...l, size: String(r.size), entry: r.entry });
    const error = a.error ?? b.error;
    // ponytail: mock skips retry/trim; a one-sided fill shows up as unhedged
    const status: PairState["status"] = a.size === b.size ? (a.size > 0 ? "open" : "failed") : "unhedged";
    return putPair({ ...pair, long: filled(pair.long, a), short: filled(pair.short, b), status, message: error, orders: 2, updatedAt: Date.now() });
  },
  async pairClose(id) {
    requireSigner();
    const pair = pairs.get(id) ?? fail("rejected", "No such pair");
    if (pair.status !== "open" && pair.status !== "unhedged") fail("rejected", `pair is ${pair.status}, nothing to close`);
    putPair({ ...pair, status: "closing", message: null, updatedAt: Date.now() });
    const close = async (l: PairLeg, side: OrderSide) => {
      if (Number(l.size) <= 0) return l;
      const req: OrderRequest = { clientId: crypto.randomUUID(), symbol: l.symbol, side, kind: { type: "market", slippageBps: pair.maxSlippageBps }, size: { unit: "base", value: l.size }, reduceOnly: true };
      return mockSource.placeOrder(l.venue, req).then(() => ({ ...l, size: "0" }), () => l);
    };
    const [long, short] = await Promise.all([close(pair.long, "sell"), close(pair.short, "buy")]);
    const flat = long.size === "0" && short.size === "0";
    return putPair({ ...pair, long, short, status: flat ? "closed" : "unhedged", message: flat ? null : "close failed on one leg", updatedAt: Date.now() });
  },
  async pairs() {
    return [...pairs.values()].sort((a, b) => b.openedAt - a.openedAt);
  },

  async updateCheck() {
    await sleep(500);
    const notes = "Several wallets, each with its own keys and algos.\nEasier Hyperliquid setup.";
    return { configured: true, current: mockVersion, available: mockVersion === MOCK_UPDATE ? null : { version: MOCK_UPDATE, notes } };
  },
  // the real app restarts here; the mock carries on as the new version
  async updateInstall(version) {
    requirePausedAlgos();
    await sleep(1500);
    lockMockSession();
    mockVersion = version;
  },

  async walletStatus() {
    return statusOf(wallet);
  },
  async walletCreate(password, touchId, name) {
    // like Rust: a disconnected wallet is reconnected, never replaced
    if (name === undefined && wallet.kind === "none" && wallet.saved) {
      return { status: activateMockWallet(activeId) };
    }
    if (name === undefined && wallet.kind !== "none") return { status: statusOf(wallet) };
    readyVault(password, touchId);
    const phrase = PHRASE_WORDS.map(() => PHRASE_WORDS[Math.floor(Math.random() * PHRASE_WORDS.length)]).join(" ");
    return { status: addMockWallet({ kind: "key", pubkey: randomBase58(44) }, true, name), phrase };
  },
  async walletDisconnect() {
    if (wallet.kind === "none") return statusOf(wallet);
    requirePausedAlgos();
    lockMockSession();
    return setMockWallet({ ...wallet, kind: "none", pubkey: undefined, saved: wallet.pubkey, savedKind: wallet.kind });
  },
  async walletImport(secret, password, touchId, name) {
    const s = secret.trim();
    const words = s.split(/\s+/);
    if (words.length !== 12 && words.length !== 24 && !/^[1-9A-HJ-NP-Za-km-z]{43,88}$/.test(s)) {
      fail("rejected", "Enter a 12 or 24 word seed phrase, or a base58 private key.");
    }
    if (name === undefined && entries.length > 0) fail("signer", 'key "main" exists; delete it first');
    readyVault(password, touchId);
    return addMockWallet({ kind: "key", pubkey: randomBase58(44) }, false, name);
  },
  async walletWatch(pubkey, name) {
    if (!PUBKEY_RE.test(pubkey.trim())) fail("rejected", "That isn't a valid Solana public key.");
    if (name === undefined && entries.length > 0) fail("signer", 'key "main" exists; delete it first');
    return addMockWallet({ kind: "watch_only", pubkey: pubkey.trim() }, false, name);
  },
  async walletExport(password) {
    // like Rust: a disconnected key is still stored, so it exports
    if (wallet.savedKind !== "key") requireSigner();
    checkAuth(password);
    return randomBase58(88);
  },
  async walletSwitch(id, pause) {
    await sleep(300);
    if (pause) [...algos.values()].filter(isRunning).forEach((a) => updateAlgo(a, { status: "paused" }));
    requirePausedAlgos();
    return activateMockWallet(id);
  },
  async walletRename(id, name) {
    if (!name.trim()) fail("rejected", "a wallet name has 1 to 32 characters");
    entries = entries.map((e) => (e.id === id ? { ...e, name: name.trim() } : e));
    return setMockWallet(wallet);
  },
  async walletPhraseConfirmed() {
    entries = entries.map((e) => (e.id === activeId ? { ...e, needsBackup: false } : e));
    return setMockWallet(wallet);
  },
  async walletDelete(password) {
    if ((wallet.savedKind ?? wallet.kind) === "key") checkAuth(password);
    requirePausedAlgos();
    const removed = activeId;
    entries = entries.filter((e) => e.id !== removed);
    if (entries.length > 0) {
      const status = activateMockWallet(entries[0].id);
      mockDesks.delete(removed);
      return status;
    }
    saveVault({ password: null, touchId: false });
    lockMockSession();
    activeId = "main";
    openMockDesk(activeId);
    return setMockWallet({ kind: "none" });
  },
  async walletBalances() {
    if (wallet.kind === "none") fail("auth", "No wallet connected");
    await sleep(200);
    return { ...walletFunds };
  },
  async walletChangePassword(oldPassword, newPassword) {
    checkAuth(oldPassword);
    if (!newPassword) fail("signer", EMPTY_PASSWORD);
    saveVault({ ...vault, password: newPassword });
  },
  async walletSetTouchId(enabled, password) {
    checkAuth(password);
    saveVault({ ...vault, touchId: enabled });
    return statusOf(wallet);
  },
  async walletMigrate() {
    return fail("signer", "wallet is already in the encrypted file");
  },

  async securityGet() {
    return security;
  },
  async securitySet(mode) {
    security = mode;
    localStorage.setItem("mock:security", JSON.stringify(mode));
    lockMockSession();
  },
  async unlockSession(password) {
    if (security.mode !== "session" || session.unlocked || wallet.kind !== "key") return;
    await sleep(600);
    checkAuth(password);
    session = { unlocked: true, lastActive: Date.now() };
  },
  async confirmSensitive(password) {
    requireSigner();
    checkAuth(password);
    approvalUntil = Date.now() + 60_000;
  },
  async confirmOrders(_orders, password) {
    requireSigner();
    checkAuth(password);
  },
  async lockSession() {
    lockMockSession();
  },
  async sessionStatus() {
    const limit = security.mode === "session" && security.minutes !== null ? security.minutes * 60_000 : null;
    if (session.unlocked && limit !== null && Date.now() >= session.lastActive + limit) lockMockSession();
    if (!session.unlocked) return { unlocked: false };
    return limit === null ? { unlocked: true } : { unlocked: true, lockAt: session.lastActive + limit };
  },
  async sessionActivity() {
    if (session.unlocked) session.lastActive = Date.now();
  },
  onSessionLocked(cb) {
    sessionLockListeners.add(cb);
    return () => void sessionLockListeners.delete(cb);
  },

  async phoenixRegister() {
    requireSigner();
    requireApproval();
    await sleep(800);
  },
  async phoenixFunds(direction, asset, amount) {
    requireSigner();
    requireApproval();
    await sleep(800);
    // shortcut: mock values SOL at $1; only the balance moving matters here
    const delta = (direction === "deposit" ? 1 : -1) * Number(amount) - (asset === "USDC" && direction === "withdraw" ? 0.5 : 0);
    if (collateral.phoenix + delta < 0) fail("rejected", "Insufficient collateral");
    const key = asset === "USDC" ? "usdc" : "sol";
    if (walletFunds[key] - Number(amount) < 0 && direction === "deposit") fail("rejected", `Not enough ${asset} in the wallet`);
    collateral.phoenix += delta;
    walletFunds[key] -= direction === "deposit" ? Number(amount) : -Number(amount);
    return randomBase58(88);
  },
  async pacificaBindAgent() {
    requireSigner();
    requireApproval();
    await sleep(800);
    setMockWallet({ ...wallet, pacificaAgent: randomBase58(44) });
  },
  async hyperliquidStart() {
    requireSigner();
    const hex = Array.from(crypto.getRandomValues(new Uint8Array(20)), (b) => b.toString(16).padStart(2, "0")).join("");
    hyperliquidAskedAt = 0;
    return setMockWallet({ ...wallet, hyperliquidPending: `0x${hex}` });
  },
  // the mock user approves the address MOCK_APPROVAL_MS after the first check
  async hyperliquidCheck() {
    requireSigner();
    await sleep(300);
    if (!wallet.hyperliquidPending) {
      if (!wallet.hyperliquid) fail("not_onboarded", "Link a Hyperliquid API wallet first");
    } else {
      hyperliquidAskedAt ||= Date.now();
      if (Date.now() - hyperliquidAskedAt < MOCK_APPROVAL_MS) return { state: "waiting" };
      linkMockHyperliquid();
    }
    return { state: "linked", wallet: statusOf(wallet), expiresAt: Date.now() + 90 * 86_400_000 };
  },
  async hyperliquidLink(secret) {
    requireSigner();
    await sleep(800);
    if (!/^(0x)?[0-9a-f]{64}$/i.test(secret.trim())) fail("signer", "want a private key: 0x and 64 hex characters");
    return linkMockHyperliquid();
  },
  async hyperliquidUnlink() {
    collateral.hyperliquid = 0;
    return setMockWallet({ ...wallet, hyperliquid: undefined, hyperliquidPending: undefined });
  },
  async pacificaClaimAccess(code) {
    requireSigner();
    await sleep(800);
    if (!code.trim()) fail("rejected", "empty access code");
  },
  async pacificaWithdraw(amount) {
    requireSigner();
    requireApproval();
    await sleep(800);
    const usd = Number(amount);
    if (!(usd >= 1)) fail("rejected", "Minimum withdraw is 1 USDC");
    if (usd > collateral.pacifica) fail("rejected", "Not enough available");
    collateral.pacifica -= usd;
    walletFunds.usdc += usd - 1;
  },
  async pacificaDeposit(amount) {
    requireSigner();
    requireApproval();
    await sleep(800);
    const usd = Number(amount);
    if (!(usd >= 10)) fail("rejected", "Minimum deposit is 10 USDC");
    if (usd > walletFunds.usdc) fail("rejected", "Not enough USDC in the wallet");
    walletFunds.usdc -= usd;
    collateral.pacifica += usd;
    return randomBase58(88);
  },
  async jupiterClaim(positionPubkey) {
    requireSigner();
    await sleep(800);
    const index = positions.findIndex((p) => p.positionPubkey === positionPubkey && p.claimable);
    if (index < 0) fail("rejected", "Nothing to claim");
    collateral.jupiter_predict += positions[index].size;
    positions = positions.filter((_, i) => i !== index);
  },
  async predictionQuote(symbol, side, outcome, size) {
    await sleep(120);
    // Flat deep book at the market's own price (matches mock fills).
    const market = marketOf("jupiter_predict", symbol) ?? fail("rejected", "Unknown market");
    const p = outcome === "no" ? 1 - lastOf(market) : lastOf(market);
    const perContract = predictFees(p);
    const amount = Number(size.value);
    if (!(amount > 0)) fail("rejected", "size must be positive");
    const buy = side === "buy";
    if (buy !== (size.unit === "usd")) fail("rejected", "buys are sized in USD, sells in shares");
    const contracts = buy ? amount / (p + perContract.protocol + perContract.venue) : amount;
    const protocolFeeUsd = contracts * perContract.protocol;
    const venueFeeUsd = contracts * perContract.venue;
    const notionalUsd = contracts * p;
    const feeUsd = protocolFeeUsd + venueFeeUsd;
    return {
      contracts,
      avgPrice: p,
      notionalUsd,
      protocolFeeUsd,
      venueFeeUsd,
      feeUsd,
      totalUsd: buy ? notionalUsd + feeUsd : notionalUsd - feeUsd,
      slippageBps: 0,
      maxPayoutUsd: contracts,
      partial: false,
    };
  },

  openStream(onEvent) {
    // like Rust: a new stream replaces the old one
    clearInterval(timer);
    emit = onEvent;
    if (wallet.kind !== "none") onEvent({ type: "desk", data: buildDesk() });
    const own = setInterval(tick, TICK_MS);
    timer = own;
    // closing an already-replaced stream must not stop its successor
    return () => {
      clearInterval(own);
      if (emit === onEvent) emit = null;
    };
  },
  // ponytail: mock streams every market regardless of subs (cheap at this size)
  setSubs() {},
  async reconnect(venue) {
    setVenue(venue, "live");
  },

  dev: {
    setVenue,
    forceOrder: (state) => {
      forcedOrder = state;
    },
    forcedOrder: () => forcedOrder,
    setCg: setCgState,
  },
};

Object.assign(mockSource, transfers(mockSource, () => wallet.pubkey ?? null, [MOCK_DEPOSIT]));
Object.assign(mockSource, orderLog(mockSource, () => wallet.pubkey ?? null));
Object.assign(mockSource, sends(mockSource, { wallet: () => wallet.pubkey ?? null, funds: walletFunds, checkAuth, fail, newSignature: () => randomBase58(88) }));
