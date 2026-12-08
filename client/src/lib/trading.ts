import type { Curve, OrderSide, Shape } from "@/gen";
import type { Market, OrderResult, Position, Side, TpSl } from "@/model";

export const TAKER_FEE = 0.0005;
/** Jupiter Predict fee band is ~2.6–4.7%; estimates use the midpoint. */
export const PREDICT_FEE = 0.035;
export const PREDICT_MIN_USD = 5;
export const LEVERAGES = [1, 2, 3, 5, 10, 20];
export const DEFAULT_SLIPPAGE_BPS = 50;
/** Large-order warning range (% of available); the max turns the guard off. */
export const LARGE_ORDER_MIN_PCT = 5;
export const LARGE_ORDER_MAX_PCT = 100;

export function estLiq(entry: number, side: Side, leverage: number) {
  return side === "short" ? entry * (1 + 1 / leverage - 0.005) : entry * (1 - 1 / leverage + 0.005);
}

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
  if (!(leg.trigger > 0)) return `${name} must be a positive price`;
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

/** Base size that loses `riskUsd` if the stop hits, floored to lot. Null if no distance or below one lot. */
export function riskSize(p: { entry: number; stop: number; riskUsd: number; lot: number }): number | null {
  const distance = Math.abs(p.entry - p.stop);
  if (!(distance > 0) || !(p.riskUsd > 0)) return null;
  const lots = Math.floor(p.riskUsd / distance / p.lot + LOT_EPSILON);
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

/** Toast for a venue OrderResult. `at` = formatted avg price, `requested` = size sent. */
export function orderOutcome(result: OrderResult, describe: string, requested: number, at: string): OrderOutcome {
  switch (result.status) {
    case "filled":
      return { level: "success", text: `Filled ${describe} @ ${at}` };
    case "partially_filled":
      return { level: "info", text: `Filled ${decimal(result.filledSize, 4)} / ${decimal(requested, 4)} · ${describe} @ ${at}. The rest is open.` };
    case "pending":
      return { level: "info", text: `Pending: ${describe}. Waiting for the venue to match it; it can't be cancelled.` };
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
