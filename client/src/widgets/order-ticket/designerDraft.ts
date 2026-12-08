import { decimal, tpslTrigger, type TpslKind } from "@/lib/trading";
import type { DesignerLevel } from "@/store/ui";
import { isStop, supportsTpsl, type AdvancedDraft, type TicketType } from "./orderTypes";
import type { LegDraft, TpslDraft, TpslLegs } from "./TpslSection";

// Chart order designer (ui-brief-3 §7), ticket side: a chart click or drag → new ticket inputs,
// and ticket inputs → the levels the chart draws. Pure; useDesignerDraft wires it to the ticket.

export const DEFAULT_TP_PCT = 1;
export const DEFAULT_SL_PCT = 0.5;
/** Scale: the far end of the range sits this far beyond the clicked price, away from the market. */
export const DEFAULT_SCALE_SPAN_PCT = 1;
const PCT_DECIMALS = 2;

/** The ticket inputs the designer reads and writes. `limit` = the limit price field. */
export type DesignerInputs = { type: TicketType; isLong: boolean; limit: string; draft: AdvancedDraft; tpsl: TpslDraft };
/** `touch` = own-side best price (Scale Side quotes from it); `decimals` = price decimals on tick. */
export type PriceContext = { last: number; touch: number; decimals: number };

/** Resting orders wait for a pullback: below the market buys, above it sells. */
const restingIsLong = (price: number, last: number) => price < last;
/** Stops wait for a breakout: above the market buys, below it sells. */
const breakoutIsLong = (price: number, last: number) => price > last;

export function designerIsLong(type: TicketType, price: number, last: number) {
  return isStop(type) ? breakoutIsLong(price, last) : restingIsLong(price, last);
}

/** Buys ladder below the market, sells above it. */
const awaySign = (isLong: boolean) => (isLong ? -1 : 1);
const pctAway = (price: number, pct: number, isLong: boolean) => price * (1 + (awaySign(isLong) * pct) / 100);
const pctBetween = (from: number, to: number) => Number(((Math.abs(to - from) / from) * 100).toFixed(PCT_DECIMALS));
const num = (s: string) => Number(s) || 0;

/** Scale Side's first and last rung prices around the touch. */
export function sideLadderEnds(touch: number, d: Pick<AdvancedDraft, "offsetPct" | "rangePct">, isLong: boolean) {
  const offset = num(d.offsetPct);
  return { from: pctAway(touch, offset, isLong), to: pctAway(touch, offset + num(d.rangePct), isLong) };
}

/** A chart click: side from where it landed, the type's price(s) there, default TP / SL. */
export function placeDesigned(inputs: DesignerInputs, price: number, ctx: PriceContext): DesignerInputs {
  const isLong = designerIsLong(inputs.type, price, ctx.last);
  const placed = { ...inputs, isLong, ...pricedAt(inputs, price, isLong, ctx) };
  if (!supportsTpsl(inputs.type)) return placed;
  const legAt = inputs.type === "market" ? pctLeg : priceLeg(price, isLong, ctx.decimals);
  return { ...placed, tpsl: defaultTpsl(inputs.tpsl, legAt) };
}

function pricedAt(inputs: DesignerInputs, price: number, isLong: boolean, ctx: PriceContext): Partial<DesignerInputs> {
  const at = (n: number) => decimal(n, ctx.decimals);
  const { draft } = inputs;
  switch (inputs.type) {
    case "limit":
    case "click":
      return { limit: at(price) };
    case "stop_market":
      return { draft: { ...draft, trigger: at(price) } };
    case "stop_limit":
      return { draft: { ...draft, trigger: at(price), stopLimit: at(price) } };
    case "scale":
      return { draft: { ...draft, priceA: at(price), priceB: at(pctAway(price, DEFAULT_SCALE_SPAN_PCT, isLong)) } };
    case "scale_side":
      return ctx.touch > 0 ? { draft: { ...draft, offsetPct: String(pctBetween(ctx.touch, price)) } } : {};
    default:
      return {};
  }
}

type LegAt = (kind: TpslKind, pct: number) => LegDraft;

/** A market order's entry moves with the book: its legs stay in % and follow it. */
const pctLeg: LegAt = (_kind, pct) => ({ mode: "pct", trigger: String(pct), limit: "" });

const priceLeg =
  (entry: number, isLong: boolean, decimals: number): LegAt =>
  (kind, pct) => ({ mode: "price", trigger: decimal(tpslTrigger(entry, pct, isLong ? "long" : "short", kind), decimals), limit: "" });

/** Legs typed in % follow the entry and stay; anything else gets the default distance. */
function defaultTpsl(tpsl: TpslDraft, legAt: LegAt): TpslDraft {
  const leg = (current: LegDraft, kind: TpslKind, pct: number) => (current.mode === "pct" && current.trigger.trim() !== "" ? current : legAt(kind, pct));
  return { open: true, tp: leg(tpsl.tp, "tp", DEFAULT_TP_PCT), sl: leg(tpsl.sl, "sl", DEFAULT_SL_PCT) };
}

/** A dragged line. An entry dragged across the market flips the side and starts over there. */
export function moveDesigned(inputs: DesignerInputs, level: DesignerLevel, price: number, ctx: PriceContext): DesignerInputs {
  const at = decimal(price, ctx.decimals);
  const { draft, tpsl } = inputs;
  switch (level) {
    case "entry":
      if (designerIsLong(inputs.type, price, ctx.last) !== inputs.isLong) return placeDesigned(inputs, price, ctx);
      if (isStop(inputs.type)) return { ...inputs, draft: { ...draft, trigger: at } };
      return { ...inputs, limit: at };
    case "limit":
      return { ...inputs, draft: { ...draft, stopLimit: at } };
    case "tp":
    case "sl":
      return { ...inputs, tpsl: { ...tpsl, [level]: { ...tpsl[level], mode: "price", trigger: at } } };
    case "from":
    case "to":
      return { ...inputs, draft: { ...draft, ...movedRange(inputs, level, price, ctx) } };
  }
}

function movedRange(inputs: DesignerInputs, end: "from" | "to", price: number, ctx: PriceContext): Partial<AdvancedDraft> {
  const at = decimal(price, ctx.decimals);
  if (inputs.type === "scale") return end === "from" ? { priceA: at } : { priceB: at };
  if (!(ctx.touch > 0)) return {};
  const ends = { ...sideLadderEnds(ctx.touch, inputs.draft, inputs.isLong), [end]: price };
  const offset = pctBetween(ctx.touch, ends.from);
  const range = Number((pctBetween(ctx.touch, ends.to) - offset).toFixed(PCT_DECIMALS));
  return { offsetPct: String(offset), rangePct: String(range) };
}

/** What the ticket would send, as chart levels. `entry` = the ticket's estimated entry (market and algos). */
export type DesignerSource = { type: TicketType; isLong: boolean; limitPrice: number; draft: AdvancedDraft; legs: TpslLegs; entry: number; touch: number };

export function designerShape(s: DesignerSource): { levels: Partial<Record<DesignerLevel, number>>; draggable: DesignerLevel[] } {
  const own = ownLevels(s);
  const levels = withoutEmpty({ ...own.levels, tp: s.legs.takeProfit?.trigger, sl: s.legs.stopLoss?.trigger });
  const draggable = (Object.keys(levels) as DesignerLevel[]).filter((l) => !(l === "entry" && own.lockedEntry));
  return { levels, draggable };
}

function ownLevels(s: DesignerSource): { levels: Partial<Record<DesignerLevel, number>>; lockedEntry?: boolean } {
  switch (s.type) {
    case "limit":
    case "click":
      return { levels: { entry: s.limitPrice } };
    case "stop_market":
      return { levels: { entry: num(s.draft.trigger) } };
    case "stop_limit":
      return { levels: { entry: num(s.draft.trigger), limit: num(s.draft.stopLimit) } };
    case "scale":
      return { levels: { from: num(s.draft.priceA), to: num(s.draft.priceB) } };
    case "scale_side":
      return { levels: s.touch > 0 ? sideLadderEnds(s.touch, s.draft, s.isLong) : {} };
    default:
      return { levels: { entry: s.entry }, lockedEntry: true };
  }
}

function withoutEmpty(levels: Partial<Record<DesignerLevel, number | undefined>>): Partial<Record<DesignerLevel, number>> {
  return Object.fromEntries(Object.entries(levels).filter(([, v]) => v !== undefined && v > 0)) as Partial<Record<DesignerLevel, number>>;
}
