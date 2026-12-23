import type { AlgoKind, Curve, Fallback, OrderOutcome, OrderSide, Shape } from "@/gen";
import type { ErrorDto, Venue } from "@/model";
import { priceWarning, scaleLadder, sideLadder, twapPlan, type Rung } from "@/lib/trading";

// Insilico-style order types (docs.insilicoterminal.com limit-tab / market). Defaults marked GUESS there.

export type TicketType = "limit" | "stop_limit" | "click" | "chase_twap" | "chase" | "scale" | "scale_side" | "market" | "stop_market" | "swarm" | "twap";
type Group = "Limit" | "Market";
/** single = placeOrder, batch = placeOrders (one signing), algo = algoStart (runs in Rust) */
export type Route = "single" | "batch" | "algo";

export const TYPE_INFO: Record<TicketType, { group: Group; name: string; route: Route }> = {
  limit: { group: "Limit", name: "Order", route: "single" },
  stop_limit: { group: "Limit", name: "Stop", route: "single" },
  click: { group: "Limit", name: "Click", route: "single" },
  chase_twap: { group: "Limit", name: "Chase TWAP", route: "algo" },
  chase: { group: "Limit", name: "Chase", route: "algo" },
  scale: { group: "Limit", name: "Scale", route: "batch" },
  scale_side: { group: "Limit", name: "Scale Side", route: "algo" },
  market: { group: "Market", name: "Order", route: "single" },
  stop_market: { group: "Market", name: "Stop", route: "single" },
  swarm: { group: "Market", name: "Swarm", route: "algo" },
  twap: { group: "Market", name: "TWAP", route: "algo" },
};

export const TYPE_MENU: { group: Group; types: TicketType[] }[] = [
  { group: "Limit", types: ["limit", "stop_limit", "click", "chase_twap", "chase", "scale", "scale_side"] },
  { group: "Market", types: ["market", "stop_market", "swarm", "twap"] },
];

export const typeLabel = (t: TicketType) => `${TYPE_INFO[t].group} · ${TYPE_INFO[t].name}`;
/** Types the size field means "total" for (split into lots, slices or rungs). */
export const isSplit = (t: TicketType) => TYPE_INFO[t].route !== "single" && t !== "chase";
export const supportsTpsl = (t: TicketType) => t === "market" || t === "limit";
export const supportsPostOnly = (t: TicketType) => t === "limit" || t === "click" || t === "scale" || t === "scale_side";
export const isStop = (t: TicketType) => t === "stop_limit" || t === "stop_market";

/** Leverage for the large-order guard. Algos trade at the venue's setting; until it is read, 1x (margin = notional), never a guess. */
export const reviewLeverage = (t: TicketType, ticketLeverage: number, venueLeverage: number | undefined) => (TYPE_INFO[t].route === "algo" ? (venueLeverage ?? 1) : ticketLeverage);

export const hasVenueTwap = (venue: Venue) => venue === "hyperliquid";
/** The venue runs this TWAP itself, so it goes on while Desk is closed. */
export const isVenueTwap = (t: TicketType, d: Pick<AdvancedDraft, "runBy">, venue: Venue) => t === "twap" && d.runBy === "venue" && hasVenueTwap(venue);

/** A price sent to the ticket fills in the limit field. Only a chart pick in Click mode places an order: a book click never does. */
export const placesAtPrice = (t: TicketType, isChartPick: boolean) => t === "click" && isChartPick;

export type ClickSide = "auto" | "buy" | "sell";

/** Every advanced input as typed; one draft shared by all types so switching keeps values. */
export type AdvancedDraft = {
  postOnly: boolean;
  trigger: string;
  stopLimit: string;
  clickSide: ClickSide;
  /** TWAP slices, Swarm lots, Scale orders */
  lots: string;
  minutes: string;
  jitter: boolean;
  irregular: boolean;
  /** TWAP: Desk sends the slices, or the venue runs it itself */
  runBy: "desk" | "venue";
  untilFill: boolean;
  chaseToPct: string;
  chaseTimeoutSecs: string;
  chasePct: string;
  fallback: Fallback;
  priceA: string;
  priceB: string;
  offsetPct: string;
  rangePct: string;
  priceShape: Shape;
  priceSkew: string;
  sizeShape: Shape;
  sizeSkew: string;
};

/** GUESS defaults (not in the docs) except Chase TWAP's 50% / market. */
export const DEFAULT_DRAFT: AdvancedDraft = {
  postOnly: false,
  trigger: "",
  stopLimit: "",
  clickSide: "auto",
  lots: "10",
  minutes: "10",
  jitter: false,
  irregular: false,
  runBy: "desk",
  untilFill: false,
  chaseToPct: "0.5",
  chaseTimeoutSecs: "",
  chasePct: "50",
  fallback: "market",
  priceA: "",
  priceB: "",
  offsetPct: "0.25",
  rangePct: "1",
  priceShape: "linear",
  priceSkew: "0.5",
  sizeShape: "linear",
  sizeSkew: "0.5",
};

export const RANGE_PRESETS_PCT = [0.5, 1, 2, 5];
export const JITTER_PCT = 20;
const BPS_PER_PCT = 100;
const TWAP_MINUTES = { min: 5, max: 12 * 60 };
/** Hyperliquid's own TWAP: whole minutes, one slice every 30 seconds. */
const VENUE_TWAP_MINUTES = { min: 5, max: 24 * 60 };
const VENUE_SLICE_SECS = 30;
const TWAP_MAX_SLICES = 1_000;
const SWARM_MAX_LOTS = 50;
const SCALE_ORDERS = { min: 2, max: 50 };
const CHASE_MAX_PCT = 50;
const LADDER_MAX_PCT = 90;
const SECONDS_PER_MINUTE = 60;

const num = (s: string) => (s.trim() === "" ? Number.NaN : Number(s));
const toBps = (pct: string) => Math.round(num(pct) * BPS_PER_PCT);
const isCount = (n: number, min: number, max: number) => Number.isInteger(n) && n >= min && n <= max;
export const curveOf = (shape: Shape, skew: string): Curve => ({ shape, skew: num(skew) });

/** Market facts the checks need. `minOrder` = max(lot, venue min size); `last` 0 = unknown. */
export type TypeContext = { venue: Venue; size: number; minOrder: number; side: OrderSide; last: number };

/** A stop must wait for the price to come to it: buys trigger above last, sells below. */
function stopSideError(d: AdvancedDraft, ctx: TypeContext, isLimit: boolean) {
  const trigger = num(d.trigger);
  if (!(ctx.last > 0)) return "Waiting for the last price";
  const buy = ctx.side === "buy";
  if (buy ? trigger <= ctx.last : trigger >= ctx.last) return `Trigger must be ${buy ? "above" : "below"} the last price`;
  const limit = num(d.stopLimit);
  if (isLimit && (buy ? limit < trigger : limit > trigger)) return `Limit must be at or ${buy ? "above" : "below"} the trigger`;
  return null;
}

/** Stop limits sit past their trigger on purpose; further than this is likely a typing slip. */
const MAX_STOP_GAP = 0.05;

/** Why the typed prices need an explicit confirm, or null. `taker`: the best price on the other side of the book. */
export function typedPriceWarning(type: TicketType, d: AdvancedDraft, p: { side: OrderSide; limitPrice: number; taker: number; last: number }): string | null {
  const { side } = p;
  const limitAt = (price: number) => priceWarning({ side, price, market: p.taker });
  // draftError already keeps the trigger on its side of the market, so only the distance is left
  const trigger = num(d.trigger);
  const triggerFar = () => priceWarning({ side, price: trigger, market: p.last, name: "Trigger", maxCross: Infinity });
  switch (type) {
    case "limit":
    case "click":
      return limitAt(p.limitPrice);
    case "stop_market":
      return triggerFar();
    case "stop_limit":
      return triggerFar() ?? priceWarning({ side, price: num(d.stopLimit), market: trigger, name: "Limit", than: "trigger", maxCross: MAX_STOP_GAP });
    case "scale":
      return limitAt(num(d.priceA)) ?? limitAt(num(d.priceB));
    default:
      return null;
  }
}

/** Every Scale rung must be a valid order on its own (curves can starve the end rungs). */
export function rungError(rungs: Rung[], minOrder: number) {
  return rungs.some((r) => r.size < minOrder) ? `A ladder order would be below the minimum ${minOrder}: use fewer orders or a flatter size curve` : null;
}

function partsError(size: number, parts: number, minOrder: number) {
  return size > 0 && size / parts < minOrder ? `Each part would be below the minimum ${minOrder}` : null;
}

function curveError(d: AdvancedDraft) {
  const bad = [d.priceSkew, d.sizeSkew].some((s) => !(num(s) >= 0 && num(s) <= 1));
  return bad ? "Skew must be 0 to 1" : null;
}

export function venueTwapError(minutes: string): string | null {
  return isCount(num(minutes), VENUE_TWAP_MINUTES.min, VENUE_TWAP_MINUTES.max) ? null : "Duration must be 5 minutes to 24 hours, whole minutes";
}

function scheduleError(d: AdvancedDraft, ctx: TypeContext) {
  const minutes = num(d.minutes);
  if (!(minutes >= TWAP_MINUTES.min && minutes <= TWAP_MINUTES.max)) return "Duration must be 5 minutes to 12 hours";
  if (!isCount(num(d.lots), 1, TWAP_MAX_SLICES)) return `Slices must be 1 to ${TWAP_MAX_SLICES}`;
  return partsError(ctx.size, num(d.lots), ctx.minOrder);
}

function chaseToError(d: AdvancedDraft) {
  if (d.untilFill) return null;
  const pct = num(d.chaseToPct);
  return pct > 0 && pct <= CHASE_MAX_PCT ? null : `Chase To must be above 0 and at most ${CHASE_MAX_PCT}%`;
}

/** Checks beyond size/price that the type's own inputs need (mirrors AlgoSpec::validate). */
export function draftError(type: TicketType, d: AdvancedDraft, ctx: TypeContext): string | null {
  switch (type) {
    case "stop_limit":
      if (!(num(d.stopLimit) > 0)) return "Enter a limit price";
      return num(d.trigger) > 0 ? stopSideError(d, ctx, true) : "Enter a trigger price";
    case "stop_market":
      return num(d.trigger) > 0 ? stopSideError(d, ctx, false) : "Enter a trigger price";
    case "chase": {
      const timeout = num(d.chaseTimeoutSecs);
      if (d.chaseTimeoutSecs.trim() !== "" && !(timeout > 0)) return "Timeout must be positive";
      return chaseToError(d);
    }
    case "twap":
      return isVenueTwap(type, d, ctx.venue) ? venueTwapError(d.minutes) : scheduleError(d, ctx);
    case "chase_twap":
      if (!isCount(num(d.chasePct), 1, 100)) return "Chase duration must be 1 to 100% of the interval";
      return scheduleError(d, ctx) ?? chaseToError(d);
    case "swarm":
      if (!isCount(num(d.lots), 1, SWARM_MAX_LOTS)) return `Lots must be 1 to ${SWARM_MAX_LOTS}`;
      return partsError(ctx.size, num(d.lots), ctx.minOrder);
    case "scale":
    case "scale_side":
      return ladderError(type, d, ctx);
    default:
      return null;
  }
}

function ladderError(type: "scale" | "scale_side", d: AdvancedDraft, ctx: TypeContext) {
  if (!isCount(num(d.lots), SCALE_ORDERS.min, SCALE_ORDERS.max)) return `Orders must be ${SCALE_ORDERS.min} to ${SCALE_ORDERS.max}`;
  if (type === "scale") {
    if (!(num(d.priceA) > 0 && num(d.priceB) > 0)) return "Enter both prices";
    if (num(d.priceA) === num(d.priceB)) return "Prices must differ";
  } else {
    const offset = num(d.offsetPct);
    const range = num(d.rangePct);
    if (!(offset >= 0)) return "Quote offset can't be negative";
    if (!(range > 0) || offset + range > LADDER_MAX_PCT) return `Range must be positive and offset + range at most ${LADDER_MAX_PCT}%`;
  }
  return curveError(d) ?? partsError(ctx.size, num(d.lots), ctx.minOrder);
}

const schedule = (d: AdvancedDraft) => ({
  durationSecs: Math.round(num(d.minutes) * SECONDS_PER_MINUTE),
  slices: num(d.lots),
  jitterPct: d.jitter ? JITTER_PCT : 0,
  irregular: d.irregular,
});

const chaseBps = (d: AdvancedDraft) => (d.untilFill ? null : toBps(d.chaseToPct));

/** Wire AlgoKind for an algo-routed type (call only after draftError passed). */
export function algoKind(type: TicketType, d: AdvancedDraft): AlgoKind {
  switch (type) {
    case "chase":
      return { type: "chase", maxDistanceBps: chaseBps(d), timeoutSecs: d.chaseTimeoutSecs.trim() === "" ? null : Math.round(num(d.chaseTimeoutSecs)) };
    case "chase_twap":
      return { type: "chase_twap", schedule: schedule(d), chasePct: num(d.chasePct), fallback: d.fallback, maxDistanceBps: chaseBps(d) };
    case "twap":
      return { type: "twap", schedule: schedule(d), slice: "market" };
    case "swarm":
      return { type: "swarm", lots: num(d.lots), irregular: d.irregular };
    case "scale_side":
      return {
        type: "scale_side",
        orders: num(d.lots),
        offsetBps: toBps(d.offsetPct),
        rangeBps: toBps(d.rangePct),
        priceCurve: curveOf(d.priceShape, d.priceSkew),
        sizeCurve: curveOf(d.sizeShape, d.sizeSkew),
        postOnly: d.postOnly,
      };
    default:
      throw new Error(`${type} is not an algo`);
  }
}

/** Rungs for the Scale / Scale Side preview (and the Scale requests); [] until the inputs are valid. */
export function ladderFor(type: TicketType, d: AdvancedDraft, p: { side: OrderSide; size: number; quote: number; tick: number; lot: number; minOrder: number; venue: Venue }): Rung[] {
  if ((type !== "scale" && type !== "scale_side") || !(p.size > 0)) return [];
  if (ladderError(type, d, { venue: p.venue, size: p.size, minOrder: p.minOrder, side: p.side, last: p.quote })) return [];
  const common = { side: p.side, orders: num(d.lots), size: p.size, priceCurve: curveOf(d.priceShape, d.priceSkew), sizeCurve: curveOf(d.sizeShape, d.sizeSkew), tick: p.tick, lot: p.lot };
  if (type === "scale") return scaleLadder({ ...common, priceA: num(d.priceA), priceB: num(d.priceB) });
  return p.quote > 0 ? sideLadder({ ...common, quote: p.quote, offsetBps: toBps(d.offsetPct), rangeBps: toBps(d.rangePct) }) : [];
}

/** Size-weighted average price of a ladder (0 when empty). */
export function ladderAverage(rungs: Rung[]) {
  const size = rungs.reduce((a, r) => a + r.size, 0);
  return size > 0 ? rungs.reduce((a, r) => a + r.price * r.size, 0) / size : 0;
}

export function formatDuration(secs: number) {
  if (secs < SECONDS_PER_MINUTE) return `${Math.round(secs)}s`;
  const m = Math.floor(secs / SECONDS_PER_MINUTE);
  const s = Math.round(secs % SECONDS_PER_MINUTE);
  return s ? `${m}m ${s}s` : `${m}m`;
}

/** Preview rows for the summary box: slices, lots, chase limit. */
export function previewRows(type: TicketType, d: AdvancedDraft, p: { size: number; lot: number; quote: number; side: OrderSide; symbol: string; decimals: number; venue: Venue }): [string, string][] {
  const lots = num(d.lots);
  if (!(p.size > 0) || !(lots > 0)) return [];
  if (isVenueTwap(type, d, p.venue)) return [["Every", `${VENUE_SLICE_SECS}s${d.irregular ? ", uneven" : ""}`], ["Runs on", "Hyperliquid, also with Desk closed"]];
  if (type === "twap" || type === "chase_twap") {
    const plan = twapPlan(p.size, lots, num(d.minutes) * SECONDS_PER_MINUTE, p.lot);
    const rows: [string, string][] = [
      ["Slices", `${lots} × ${d.irregular ? "~" : ""}${plan.slice} ${p.symbol}`],
      ["Every", `${formatDuration(plan.intervalSecs)}${d.jitter ? ` ±${JITTER_PCT}%` : ""}`],
    ];
    if (type === "chase_twap") rows.push(["Chase each", formatDuration((plan.intervalSecs * num(d.chasePct)) / 100)]);
    return rows;
  }
  if (type === "swarm") return [["Lots", `${lots} × ${d.irregular ? "~" : ""}${twapPlan(p.size, lots, 0, p.lot).slice} ${p.symbol}`]];
  if (type === "chase") {
    if (d.untilFill || !(p.quote > 0)) return [["Chase to", "Until filled"]];
    const away = (p.quote * num(d.chaseToPct)) / 100;
    return [["Chase to", (p.side === "buy" ? p.quote + away : p.quote - away).toFixed(p.decimals)]];
  }
  return [];
}

export type BatchSummary = { placed: number; failed: number; unknownIds: string[]; firstError?: ErrorDto };

/** Counts a placeOrders answer; `ids` are the request client ids in order (to reconcile unknowns). */
export function summarizeBatch(outcomes: OrderOutcome[], ids: string[]): BatchSummary {
  const summary: BatchSummary = { placed: 0, failed: 0, unknownIds: [] };
  outcomes.forEach((o, i) => {
    if (o.result && o.result.status !== "rejected" && o.result.status !== "cancelled") summary.placed++;
    else if (o.error?.kind === "unknown") summary.unknownIds.push(ids[i]);
    else {
      summary.failed++;
      summary.firstError ??= o.error ?? { kind: "rejected", message: o.result?.message ?? "rejected" };
    }
  });
  return summary;
}
