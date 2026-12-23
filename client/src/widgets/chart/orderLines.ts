import { formatNumber } from "@/lib/format";
import { decimal, stepDecimals } from "@/lib/trading";
import { VENUE_LABEL, type Desk, type Market, type OpenOrder, type Position, type Venue } from "@/model";
import { NEG, MUTED, POS, UP, WARN } from "./colors";
import type { ChartLine } from "./useChartLines";

// Desk positions and open orders → chart lines for one perp market (C4). Pure: the chart widget
// renders them through useChartLines and runs the actions.

const SIZE_DECIMALS_WITHOUT_LOT = 6;
const RESTING: OpenOrder["status"][] = ["open", "partially_filled"];
const SIDE_LABEL: Record<OpenOrder["side"], string> = { buy: "Buy", sell: "Sell" };

export type TpslLeg = "takeProfit" | "stopLoss";
const TPSL_LEGS: TpslLeg[] = ["takeProfit", "stopLoss"];
export const LEG_TAG: Record<TpslLeg, string> = { takeProfit: "TP", stopLoss: "SL" };
const LEG_COLOR: Record<TpslLeg, string> = { takeProfit: POS, stopLoss: WARN };
/** Trigger rows in openOrders: take_profit_market / _limit, stop_market / _limit. */
const LEG_ORDER_TYPE: Record<TpslLeg, string> = { takeProfit: "take_profit", stopLoss: "stop" };

/** `deskPrice` = what the desk reports (the line may show a dragged price instead). */
export type LineAction =
  | { kind: "tpsl"; leg: TpslLeg; position: Position; trigger?: OpenOrder; deskPrice: number }
  | { kind: "limit"; order: RestingLimit; deskPrice: number }
  | { kind: "stop"; order: OpenOrder; deskPrice: number };
/** Lines with an action are clickable and draggable; entry and liquidation are locked. */
export type OrderLine = ChartLine & { action?: LineAction };
/** Dragged lines by id: shown at `to` while the desk still reports `from`. */
export type Moved = Record<string, { from: number; to: number }>;
export type LineScope = { market: Pick<Market, "symbol" | "venue" | "tick" | "decimals" | "lot">; merged: boolean };

export type RestingLimit = OpenOrder & { price: number };
export type Format = { price: (n: number) => string; size: (n: number) => string; venue: (v: Venue) => string };

export function priceDecimals(market: Pick<Market, "tick" | "decimals">) {
  return stepDecimals(market.tick, market.decimals);
}

/** Nearest tick, as a clean float (no 194.50000000001). */
export function snapToTick(price: number, market: Pick<Market, "tick" | "decimals">) {
  const ticks = market.tick > 0 ? Math.round(price / market.tick) * market.tick : price;
  return Number(decimal(ticks, priceDecimals(market)));
}

/** Merged charts take every venue's account for the coin; labels then name the venue. */
export function orderLines(desk: Desk | null, scope: LineScope, moved: Moved = {}): OrderLine[] {
  if (!desk) return [];
  const { market, merged } = scope;
  const accounts = desk.venues.filter((v) => merged || v.venue === market.venue);
  const orders = accounts.flatMap((v) => v.openOrders).filter((o) => o.symbol === market.symbol);
  const positions = accounts.flatMap((v) => v.positions).filter((p) => p.kind === "perp" && p.symbol === market.symbol);
  const format = formatFor(scope);
  return [
    ...positions.flatMap((p) => positionLines(p, orders, format, moved)),
    ...orders.filter(isRestingLimit).map((o) => limitLine(o, format, moved)),
    ...orders.flatMap((o) => stopEntryLine(o, format, moved) ?? []),
  ];
}

export function formatFor({ market, merged }: LineScope): Format {
  const sizeDecimals = stepDecimals(market.lot, SIZE_DECIMALS_WITHOUT_LOT);
  return {
    price: (n) => formatNumber(n, priceDecimals(market)),
    size: (n) => decimal(n, sizeDecimals),
    venue: (v) => (merged ? ` · ${VENUE_LABEL[v]}` : ""),
  };
}

const shownPrice = (moved: Moved, id: string, deskPrice: number) => (moved[id]?.from === deskPrice ? moved[id].to : deskPrice);

/** Drops moves the desk has caught up with (or whose line is gone); same object when none. */
export function pruneMoved(moved: Moved, lines: OrderLine[]): Moved {
  const deskPrices = new Map(lines.map((l) => [l.id, l.action?.deskPrice]));
  const live = Object.entries(moved).filter(([id, m]) => deskPrices.get(id) === m.from);
  return live.length === Object.keys(moved).length ? moved : Object.fromEntries(live);
}

function positionLines(p: Position, orders: OpenOrder[], f: Format, moved: Moved): OrderLine[] {
  const key = `${p.venue}:${p.symbol}:${p.side}`;
  const entry: OrderLine = {
    id: `${key}:entry`,
    price: p.entry,
    color: MUTED,
    label: `Entry ${f.size(p.size)} @ ${f.price(p.entry)}${f.venue(p.venue)}`,
    draggable: false,
  };
  const liq: OrderLine[] =
    p.liqPx !== undefined && p.liqPx > 0
      ? [{ id: `${key}:liq`, price: p.liqPx, color: NEG, label: `Liq ${f.price(p.liqPx)}${f.venue(p.venue)}`, draggable: false }]
      : [];
  const legs = TPSL_LEGS.flatMap((leg) => tpslLine(p, leg, orders, f, moved) ?? []);
  return [entry, ...liq, ...legs];
}

function isTriggerOf(o: OpenOrder, p: Position, leg: TpslLeg) {
  const closingSide = p.side === "long" ? "sell" : "buy";
  return o.venue === p.venue && o.side === closingSide && o.reduceOnly && o.orderType.startsWith(LEG_ORDER_TYPE[leg]);
}

function tpslLine(p: Position, leg: TpslLeg, orders: OpenOrder[], f: Format, moved: Moved): OrderLine | null {
  const trigger = orders.find((o) => isTriggerOf(o, p, leg));
  const deskPrice = p[leg] ?? trigger?.triggerPrice;
  if (deskPrice === undefined) return null;
  const id = `${p.venue}:${p.symbol}:${p.side}:${leg}`;
  const price = shownPrice(moved, id, deskPrice);
  return {
    id,
    price,
    color: LEG_COLOR[leg],
    label: `${LEG_TAG[leg]} ${f.price(price)}${f.venue(p.venue)}`,
    draggable: true,
    action: { kind: "tpsl", leg, position: p, trigger, deskPrice },
  };
}

function isRestingLimit(o: OpenOrder): o is RestingLimit {
  return o.orderType === "limit" && o.price !== undefined && RESTING.includes(o.status);
}

/** A resting trigger order that opens a position. */
function stopEntryLine(o: OpenOrder, f: Format, moved: Moved): OrderLine | null {
  if (o.reduceOnly || o.triggerPrice === undefined || !RESTING.includes(o.status)) return null;
  const id = `stop:${o.venue}:${o.venueOrderId}`;
  const price = shownPrice(moved, id, o.triggerPrice);
  return {
    id,
    price,
    color: UP,
    label: `Stop ${o.side} ${f.size(o.size)} @ ${f.price(price)}${f.venue(o.venue)}`,
    draggable: true,
    lineStyle: "dotted",
    action: { kind: "stop", order: o, deskPrice: o.triggerPrice },
  };
}

function limitLine(o: RestingLimit, f: Format, moved: Moved): OrderLine {
  const id = `order:${o.venue}:${o.venueOrderId}`;
  const price = shownPrice(moved, id, o.price);
  return {
    id,
    price,
    color: UP,
    label: `${SIDE_LABEL[o.side]} ${f.size(o.size)} @ ${f.price(price)}${f.venue(o.venue)}`,
    draggable: true,
    action: { kind: "limit", order: o, deskPrice: o.price },
  };
}
