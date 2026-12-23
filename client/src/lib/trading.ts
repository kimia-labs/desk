import type { Curve, MarginMode, OrderSide, Shape } from "@/gen";
import { formatNumber, formatUsd } from "@/lib/format";
import type { Market, OrderAnswer, Position, Side, TpSl, VenueAccount } from "@/model";

export const TAKER_FEE = 0.0005;
export const PREDICT_MIN_USD = 5;
export const LEVERAGES = [1, 2, 3, 5, 10, 20];
export const DEFAULT_SLIPPAGE_BPS = 50;
/** What a trader may set: tighter hardly ever fills, wider gives the fill away on a thin book. */
export const SLIPPAGE_RANGE_BPS = { min: 5, max: 500 };
/** Panic has to get out: never held to less than this. */
const PANIC_SLIPPAGE_BPS = 300;
/** The saved setting, held to the range whatever was stored. */
export const slippageInRange = (bps: number) => Math.min(SLIPPAGE_RANGE_BPS.max, Math.max(SLIPPAGE_RANGE_BPS.min, Math.round(bps) || DEFAULT_SLIPPAGE_BPS));
export const panicSlippage = (bps: number) => Math.max(PANIC_SLIPPAGE_BPS, slippageInRange(bps));
/** Size step when the venue doesn't give one. */
export const DEFAULT_LOT = 0.01;
/** Large-order warning range (% of available); the max turns the guard off. */
export const LARGE_ORDER_MIN_PCT = 5;
export const LARGE_ORDER_MAX_PCT = 100;

/** Maintenance margin as a share of notional; half the initial margin at max leverage when the venue gives no number. */
export const maintMarginOf = (m: Market | undefined) => m?.costs?.maintMargin || (m?.maxLeverage ? 0.5 / m.maxLeverage : undefined);

/** How far (share of the price) our price for a held position may be from the venue's own before nothing here is trusted. */
const LIQ_TOLERANCE = 0.05;
const signedPerp = (p: Position) => (p.side === "short" ? -p.size : p.size);

/** "xyz" of "xyz:TSLA": Hyperliquid keeps separate money per builder exchange. "" for a venue's own markets. */
export const groupOf = (symbol: string) => (symbol.includes(":") ? symbol.split(":")[0] : "");

/** One balance behind positions and coins alike: what an isolated or builder position leaves for the rest isn't known. */
function isUnified(a: VenueAccount) {
  const coins = (a.balances ?? []).reduce((sum, b) => sum + (b.usd ?? 0), 0);
  return coins > 0 && Math.abs(coins - a.equityUsd) < 0.01;
}

/** What new orders on `symbol` can use. Undefined: the venue didn't report it. */
export function availableFor(account: VenueAccount | undefined, symbol: string): number | undefined {
  const group = groupOf(symbol);
  if (!account || !group || account.availableUsd === undefined || isUnified(account)) return account?.availableUsd;
  return account.pools?.find((p) => p.group === group)?.availableUsd ?? 0;
}

/** Money that backs the cross positions of `group`; undefined when the venue doesn't say. */
function crossEquity(a: VenueAccount, group: string): number | undefined {
  const isApart = (q: Position) => q.kind === "perp" && (q.marginMode === "isolated" || groupOf(q.symbol) !== group);
  if (isUnified(a)) return group || a.positions.some(isApart) ? undefined : a.equityUsd;
  const pools = a.pools ?? [];
  const own = group ? pools.find((p) => p.group === group)?.equityUsd : a.equityUsd - pools.reduce((sum, p) => sum + p.equityUsd, 0);
  if (own === undefined) return undefined;
  return a.positions.reduce((sum, q) => (q.marginMode === "isolated" && q.kind === "perp" && groupOf(q.symbol) === group ? sum - q.equityUsd : sum), own);
}

/**
 * Liquidation price of the market's whole position once an order fills: the price x where
 *   equity - fee + held * (x - mark) + order * (x - fill) = other positions' maintenance + maintenance * |held + order| * x
 * Cross: the account's equity (or the builder exchange's own), less what isolated positions keep to themselves. Leverage isn't
 * in it: it only sets the margin asked for. Isolated: only the position's own margin counts, and what the order adds to it at
 * `leverage`; the fee is paid from the account.
 * null = no price gets there; undefined = can't be trusted (account not live, a missing number, an order against an isolated
 * position, or it doesn't match the venue's own price for what is held).
 * `size` 0 = the held position as it is. `mode`: the market's setting, used when nothing is held there.
 * shortcut: other coins stay at their mark, and one maintenance rate per market; read size tiers when a venue sends them.
 */
export function estLiq(p: {
  account?: VenueAccount;
  maintOf: (symbol: string) => number | undefined;
  symbol: string;
  side: PerpSide;
  size: number;
  price: number;
  feeUsd?: number;
  mode?: MarginMode;
  leverage?: number;
}): number | null | undefined {
  const { account } = p;
  if (!account || account.status !== "ok" || !(p.size >= 0) || !(p.price > 0)) return undefined;
  const group = groupOf(p.symbol);
  const perps = account.positions.filter((q) => q.kind === "perp" && groupOf(q.symbol) === group);
  const target = perps.find((q) => q.symbol === p.symbol);
  const isIsolated = (target?.marginMode ?? p.mode) === "isolated";
  const held = isIsolated ? (target ? [target] : []) : perps.filter((q) => q.marginMode !== "isolated");
  const maint = p.maintOf(p.symbol);
  if (maint === undefined || held.some((q) => !(q.mark > 0) || p.maintOf(q.symbol) === undefined)) return undefined;
  // a venue gives back margin its own way when an isolated position shrinks or flips
  if (isIsolated && p.size > 0 && (!p.leverage || (target && target.side !== p.side))) return undefined;
  const equity = isIsolated ? (target?.equityUsd ?? 0) : crossEquity(account, group);
  const added = isIsolated && p.size > 0 ? (p.size * p.price) / p.leverage! : 0;
  if (equity === undefined || !(equity + added > 0)) return undefined;

  const liqOf = (symbol: string, rate: number, order: number, fill: number, money: number) => {
    let size = order;
    let basis = order * fill;
    let otherMaint = 0;
    for (const q of held) {
      if (q.symbol === symbol) {
        size += signedPerp(q);
        basis += signedPerp(q) * q.mark;
      } else otherMaint += q.size * q.mark * p.maintOf(q.symbol)!;
    }
    return size === 0 ? undefined : (basis + otherMaint - money) / (size - rate * Math.abs(size));
  };
  const isLikeVenue = (q: Position) => {
    const own = liqOf(q.symbol, p.maintOf(q.symbol)!, 0, 0, equity);
    return q.liqPx === undefined || own === undefined || Math.abs(Math.max(0, own) - q.liqPx) <= LIQ_TOLERANCE * Math.max(q.mark, q.liqPx);
  };
  if (!held.every(isLikeVenue)) return undefined;
  const liq = liqOf(p.symbol, maint, p.side === "long" ? p.size : -p.size, p.price, equity + added - (isIsolated ? 0 : (p.feeUsd ?? 0)));
  return liq === undefined || liq > 0 ? liq : null;
}

/** Leverage the account trades this market at: its position's, else the venue's setting; not known = 1x (margin = notional), never a guess. */
export const heldLeverage = (p: Position | undefined, venueSetting?: number | null) => Math.max(1, p && p.margin > 0 ? (p.size * p.mark) / p.margin : (venueSetting ?? 1));

export function marginFor(notional: number, leverage: number) {
  return notional / leverage;
}

/** Index of the position an order on `side` would reduce (the opposite perp on the same market), or -1. */
export function findReducible(positions: Position[], market: Market, side: Side) {
  const opposite = side === "long" ? "short" : "long";
  return positions.findIndex(
    (p) => p.kind === "perp" && p.venue === market.venue && p.symbol === market.symbol && p.side === opposite,
  );
}

/** Decimal string for the wire (Rust parses exact decimals; never send floats). */
export function decimal(n: number, decimals: number) {
  return String(Number(n.toFixed(decimals)));
}

/** Unknown balance (venue didn't report) never blocks; the venue rejects if short. */
export function insufficient(cost: number, available: number | undefined) {
  return available !== undefined && cost > available;
}

/** Decimals of a step like 0.001 → 3. */
export function stepDecimals(step: number | undefined, fallback: number) {
  if (!step) return fallback;
  const s = String(step);
  return s.includes("e-") ? Number(s.split("e-")[1]) : (s.split(".")[1]?.length ?? 0);
}

export type PerpSide = Extract<Side, "long" | "short">;
export type TpslKind = "tp" | "sl";
/** Parsed leg prices; `limit` undefined = market once triggered. */
export type TpslLeg = { trigger: number; limit?: number };
export type TpslErrors = { takeProfit?: string; stopLoss?: string };

const TPSL_NAME: Record<TpslKind, string> = { tp: "Take profit", sl: "Stop loss" };

/** Trigger `pct`% (5 = 5%) from entry, toward profit for TP and toward loss for SL. */
export function tpslTrigger(entry: number, pct: number, side: PerpSide, kind: TpslKind) {
  const isAbove = (side === "long") === (kind === "tp");
  return entry * (1 + (isAbove ? pct : -pct) / 100);
}

function tpslLegError(leg: TpslLeg | undefined, entry: number, side: PerpSide, kind: TpslKind) {
  if (!leg) return undefined;
  const name = TPSL_NAME[kind];
  if (!(leg.trigger > 0)) return leg.limit === undefined ? `${name} must be a positive price` : `${name} needs a trigger price`;
  if (leg.limit !== undefined && !(leg.limit > 0)) return `${name} limit must be a positive price`;
  if (!(entry > 0)) return undefined;
  const isAbove = (side === "long") === (kind === "tp");
  if (isAbove && leg.trigger <= entry) return `${name} must be above entry`;
  if (!isAbove && leg.trigger >= entry) return `${name} must be below entry`;
  return undefined;
}

/** Per-leg error: long TP above entry, SL below (short inverse); prices positive. Unknown entry skips the side check. */
export function validateTpsl(p: { entry: number; side: PerpSide; takeProfit?: TpslLeg; stopLoss?: TpslLeg }): TpslErrors {
  const takeProfit = tpslLegError(p.takeProfit, p.entry, p.side, "tp");
  const stopLoss = tpslLegError(p.stopLoss, p.entry, p.side, "sl");
  return { ...(takeProfit && { takeProfit }), ...(stopLoss && { stopLoss }) };
}

/** Wire TpSl with prices rounded to `decimals` (tick); null when the leg is unset. */
export function wireTpsl(leg: TpslLeg | undefined, decimals: number): TpSl | null {
  if (!leg) return null;
  return {
    triggerPrice: decimal(leg.trigger, decimals),
    limitPrice: leg.limit === undefined ? null : decimal(leg.limit, decimals),
  };
}

/** Floating-point slack so 0.3 / 0.1 floors to 3, not 2. */
const LOT_EPSILON = 1e-9;

/** Base size that loses `riskUsd` if the stop hits, `feeRate` paid on the way in and out, floored to lot. Null if no distance or below one lot. */
export function riskSize(p: { entry: number; stop: number; riskUsd: number; lot: number; feeRate?: number }): number | null {
  const distance = Math.abs(p.entry - p.stop);
  if (!(distance > 0) || !(p.riskUsd > 0)) return null;
  const lots = Math.floor(p.riskUsd / (distance + (p.feeRate ?? 0) * (p.entry + p.stop)) / p.lot + LOT_EPSILON);
  if (lots <= 0) return null;
  return Number((lots * p.lot).toFixed(stepDecimals(p.lot, 6)));
}

/** Float slack for "is this a whole number of steps" (0.3 / 0.1 = 2.9999999999999996). */
const STEP_EPSILON = 1e-6;

export function isOnStep(value: number, step: number) {
  const units = value / step;
  return Math.abs(units - Math.round(units)) < STEP_EPSILON;
}

/** `value` floored to a whole number of `step`s. */
export const floorToStep = (value: number, step: number) => onStep(Math.floor(value / step + LOT_EPSILON), step);

/** Why a base size can't be sent: below the minimum, or (when `lot` is known) not a whole number of lots. */
export function sizeError(size: number, { minOrder, lot, symbol }: { minOrder: number; lot?: number; symbol: string }): string | null {
  if (size < minOrder) return `Minimum ${minOrder} ${symbol}`;
  if (lot && !isOnStep(size, lot)) return `Size must be a multiple of ${lot}`;
  return null;
}

/** Smallest order in base units: the lot, the venue's minimum size, and its minimum USD value at `price` (0 = unknown). */
export function minOrderSize(m: Pick<Market, "lot" | "minSize" | "minNotionalUsd">, price: number, lot = m.lot ?? DEFAULT_LOT): number {
  const forValue = m.minNotionalUsd && price > 0 ? onStep(Math.ceil(m.minNotionalUsd / price / lot - LOT_EPSILON), lot) : 0;
  return Math.max(lot, m.minSize ?? 0, forValue);
}

/** "Minimum 0.06 SOL ($11.80)" */
export const minOrderText = (minOrder: number, symbol: string, price: number) =>
  `Minimum ${decimal(minOrder, 8)} ${symbol}${price > 0 ? ` (${formatUsd(minOrder * price)})` : ""}`;

/** A limit further through the market than this, or this far from it on either side, is likely a typing slip. */
const MAX_CROSS = 0.01;
const MAX_AWAY = 0.2;

/**
 * Why a price needs an explicit confirm, or null. `market` = what a taker pays now: the ask for a buy, the bid for a sell.
 * `than` names it in the text.
 */
export function priceWarning(p: { side: OrderSide; price: number; market: number; name?: string; than?: string; maxCross?: number }): string | null {
  const { side, price, market, name = "Price", than = "market", maxCross = MAX_CROSS } = p;
  if (!(market > 0)) return `No live price to check the ${name.toLowerCase()} against`;
  const gap = price / market - 1;
  const crossed = side === "buy" ? gap : -gap;
  if (crossed <= maxCross && Math.abs(gap) <= MAX_AWAY) return null;
  return `${name} is ${formatNumber(Math.abs(gap) * 100, 1)}% ${gap > 0 ? "above" : "below"} the ${than}`;
}

/**
 * An exit more than 3x (or under a third) of the price is likely a slip: one digit too many or too few on
 * the right side of the price always lands at least 10x away, while a stop 60% away is still left alone.
 */
const MAX_EXIT_RATIO = 3;
const isFarOff = (a: number, b: number) => Math.max(a / b, b / a) > MAX_EXIT_RATIO;

/**
 * Why typed exits need an explicit confirm, or null. `price`: the entry, or the mark of an open position (`than` names it).
 * `liqs`: liquidation prices the stop has to come before; one on the other side of the price is another position's.
 */
export function exitWarning(p: { side: Side; price: number; than?: string; liqs: (number | null | undefined)[]; takeProfit?: TpslLeg; stopLoss?: TpslLeg }): string | null {
  const { side, price, than = "entry", stopLoss } = p;
  if (!(price > 0)) return null;
  const notes: string[] = [];
  const isPast = (liq: number | null | undefined) =>
    !!liq && !!stopLoss && (side === "long" ? liq < price && stopLoss.trigger <= liq : liq > price && stopLoss.trigger >= liq);
  if (p.liqs.some(isPast)) notes.push("Stop loss is past the liquidation price, so the position would be liquidated first");
  for (const [name, leg] of [[TPSL_NAME.tp, p.takeProfit], [TPSL_NAME.sl, stopLoss]] as const) {
    if (!leg) continue;
    if (isFarOff(leg.trigger, price)) notes.push(`${name} is ${formatNumber(Math.abs(leg.trigger / price - 1) * 100, 1)}% away from the ${than}`);
    if (leg.limit !== undefined && isFarOff(leg.limit, leg.trigger)) notes.push(`${name} limit is far from its trigger`);
  }
  return notes.join(". ") || null;
}

/** Why a typed price can't be sent: not positive, or off the market's tick. */
export function priceError(price: number, tick: number, name = "Price"): string | null {
  if (!(price > 0)) return `${name} must be above 0`;
  return isOnStep(price, tick) ? null : `${name} must be a multiple of ${tick}`;
}

/** Leverage must be 1x up to the market's max (unknown max never blocks). */
export function leverageError(leverage: number, maxLeverage: number | undefined): string | null {
  if (!(leverage >= 1)) return "Leverage must be at least 1x";
  return maxLeverage !== undefined && leverage > maxLeverage ? `Max leverage on this market is ${maxLeverage}x` : null;
}

const AMOUNT_RE = /^\d+(\.\d+)?$/;

/** Why a deposit / withdraw amount can't be sent. Unknown `available` never blocks (the venue rejects if short). */
export function fundsError(amount: string, p: { asset: string; decimals: number; min?: number; available?: number }): string | null {
  if (!AMOUNT_RE.test(amount) || !(Number(amount) > 0)) return "Enter an amount";
  if ((amount.split(".")[1]?.length ?? 0) > p.decimals) return `${p.asset} allows ${p.decimals} decimals`;
  if (p.min !== undefined && Number(amount) < p.min) return `Minimum ${p.min} ${p.asset}`;
  if (insufficient(Number(amount), p.available)) return "Exceeds available";
  return null;
}

export const MAX_SIZE_PRESETS = 4;

/** "100, 500,1000" → [100, 500, 1000]; null unless 1–4 distinct positive numbers. */
export function parseSizePresets(text: string): number[] | null {
  const parts = text.split(",").map((s) => s.trim()).filter(Boolean);
  const values = [...new Set(parts.map(Number))];
  if (values.length === 0 || values.length > MAX_SIZE_PRESETS) return null;
  if (values.some((v) => !Number.isFinite(v) || v <= 0)) return null;
  return values;
}

export type ReviewOrder =
  | { kind: "perp"; notional: number; leverage: number; reduceOnly: boolean }
  | { kind: "prediction"; amountUsd: number };

/**
 * Review popup before sending? confirmOrders reviews everything; otherwise the fat-finger guard
 * reviews when the stake (perp margin / prediction USD) exceeds largeOrderPct of available.
 * Reduce-only never reviews; unknown or empty balance can't be guarded. `pct` set when the guard fired.
 */
export function needsReview(
  order: ReviewOrder,
  available: number | undefined,
  settings: { confirmOrders: boolean; largeOrderPct: number },
): { review: boolean; pct?: number } {
  if (order.kind === "perp" && order.reduceOnly) return { review: false };
  const stake = order.kind === "perp" ? marginFor(order.notional, order.leverage) : order.amountUsd;
  const pct = available && available > 0 ? (stake / available) * 100 : 0;
  const isGuardOn = settings.largeOrderPct < LARGE_ORDER_MAX_PCT;
  if (isGuardOn && pct > settings.largeOrderPct) return { review: true, pct };
  return { review: settings.confirmOrders };
}

export type OrderOutcome ={ level: "success" | "info" | "error"; text: string };

/** " · 412 ms" for toasts; empty when it wasn't timed (e.g. found by a later status check). */
export const tookText = (r: OrderAnswer) => (r.latencyMs == null ? "" : ` · ${formatNumber(r.latencyMs, 0)} ms`);

/** A venue only adds a message to a fill when something is wrong with it, like a stop-loss it didn't take. */
export const filledOutcome = (o: OrderOutcome, message: string | null): OrderOutcome => (message ? { level: "error", text: `${o.text.replace(/\.$/, "")}. ${message}` } : o);

/** Toast for a venue's answer. `at` = formatted avg price, `requested` = size sent. */
export function orderOutcome(result: OrderAnswer, describe: string, requested: number, at: string): OrderOutcome {
  switch (result.status) {
    case "filled":
      return filledOutcome({ level: "success", text: `Filled ${describe} @ ${at}${tookText(result)}` }, result.message);
    case "partially_filled":
      return filledOutcome({ level: "info", text: `Filled ${decimal(result.filledSize, 8)} / ${decimal(requested, 8)} · ${describe} @ ${at}${tookText(result)}. The rest is open.` }, result.message);
    case "pending":
      return { level: "info", text: `Pending: ${describe}${tookText(result)}. Waiting for the venue to match it; it can't be cancelled.` };
    case "open":
      return { level: "info", text: `Resting ${describe}` };
    default:
      return { level: "error", text: `Order ${result.status}: ${result.message ?? describe}` };
  }
}

// ---- ladders and lot splits (same maths as crates/engine/src/algo/plan.rs) ----

const BPS = 10_000;
/** Keeps the smallest curve weight above zero so no rung gets nothing. */
const SIZE_FLOOR = 0.05;
const CURVE_POWER: Record<Shape, number | undefined> = { linear: undefined, cubic: 3, exponential: 5 };

export type Rung = { price: number; size: number };

const onStep = (units: number, step: number) => Number((units * step).toFixed(stepDecimals(step, 6)));
const clamp01 = (x: number) => Math.min(1, Math.max(0, x));

/** Where along [0, 1] point t sits. Skew 0 bunches toward 0, skew 1 toward 1; linear = even. */
export function curvePos(c: Curve, t: number) {
  const k = CURVE_POWER[c.shape];
  if (k === undefined) return t;
  const s = clamp01(c.skew);
  return (1 - s) * t ** k + s * (1 - (1 - t) ** k);
}

/** Relative size at point t. Linear = equal; skew 0 favours t = 0, skew 1 favours t = 1. */
export function curveWeight(c: Curve, t: number) {
  const k = CURVE_POWER[c.shape];
  if (k === undefined) return 1;
  const s = clamp01(c.skew);
  return (SIZE_FLOOR + (1 - s) * (1 - t) + s * t) ** (k - 1);
}

const steps = (n: number) => Array.from({ length: n }, (_, i) => i / (Math.max(n, 2) - 1));

/** `total` over the weights, each floored to `lot`, the remainder on the last so the sum is exact. */
export function splitSize(total: number, weights: number[], lot: number): number[] {
  if (weights.length === 0) return [];
  const units = Math.floor(total / lot + LOT_EPSILON);
  const sum = weights.reduce((a, w) => a + w, 0);
  const head = weights.slice(0, -1).map((w) => Math.floor((units * w) / sum + LOT_EPSILON));
  const last = units - head.reduce((a, u) => a + u, 0);
  return [...head, last].map((u) => onStep(u, lot));
}

/**
 * Scale between two prices (any order). t = 0 is the end farthest from the market (low for buys,
 * high for sells), so skew 1 bunches toward the market on both sides.
 */
export function scaleLadder(p: { side: OrderSide; priceA: number; priceB: number; orders: number; size: number; priceCurve: Curve; sizeCurve: Curve; tick: number; lot: number }): Rung[] {
  const [low, high] = p.priceA < p.priceB ? [p.priceA, p.priceB] : [p.priceB, p.priceA];
  const [far, near] = p.side === "buy" ? [low, high] : [high, low];
  const ts = steps(p.orders);
  const sizes = splitSize(p.size, ts.map((t) => curveWeight(p.sizeCurve, t)), p.lot);
  return ts.map((t, i) => ({ price: onStep(Math.round((far + (near - far) * curvePos(p.priceCurve, t)) / p.tick), p.tick), size: sizes[i] }));
}

/**
 * Scale Side: `offsetBps` to `offsetBps + rangeBps` away from `quote`, below for buys and above for
 * sells, rounded away from the market. t = 0 is the rung nearest the quote.
 */
export function sideLadder(p: { side: OrderSide; quote: number; orders: number; offsetBps: number; rangeBps: number; size: number; priceCurve: Curve; sizeCurve: Curve; tick: number; lot: number }): Rung[] {
  const ts = steps(p.orders);
  const sizes = splitSize(p.size, ts.map((t) => curveWeight(p.sizeCurve, t)), p.lot);
  return ts.map((t, i) => {
    const away = (p.quote * (p.offsetBps + p.rangeBps * curvePos(p.priceCurve, t))) / BPS;
    const units = p.side === "buy" ? Math.floor((p.quote - away) / p.tick + LOT_EPSILON) : Math.ceil((p.quote + away) / p.tick - LOT_EPSILON);
    return { price: onStep(units, p.tick), size: sizes[i] };
  });
}

/** Even TWAP slice (floored to lot; the last one takes the rest) and the gap between slices. */
export function twapPlan(size: number, slices: number, durationSecs: number, lot: number) {
  return { slice: onStep(Math.floor(size / slices / lot + LOT_EPSILON), lot), intervalSecs: durationSecs / slices };
}
