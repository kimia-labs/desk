import { formatNumber } from "@/lib/format";
import type { OpenOrder, OrderSide } from "@/model";
import type { BookLevel } from "@/widgets/orderbook/book";

export type DomRow = { price: number; bid?: number; ask?: number; isBestBid: boolean; isBestAsk: boolean };
export type Ladder = { rows: DomRow[]; midIndex: number };
export type OrdersAt = { buy: number; sell: number; orders: OpenOrder[] };

/** Ladder reach each side of mid; coarser grouping reaches deeper into the book. */
export const MAX_ROWS_EACH_SIDE = 100;

const BUCKET_EPSILON = 1e-9;
const COMPACT_UNITS: [number, string][] = [
  [1e9, "B"],
  [1e6, "M"],
  [1e3, "K"],
];

export const bucketOf = (price: number, step: number) => Math.round(price / step);

/** groupLevels' rounding: buys (bids) down, sells (asks) up. */
export function sideBucket(price: number, step: number, side: OrderSide) {
  return side === "buy" ? Math.floor(price / step + BUCKET_EPSILON) : Math.ceil(price / step - BUCKET_EPSILON);
}

function sizesByBucket(levels: BookLevel[], step: number) {
  return new Map(levels.map((l) => [bucketOf(l.price, step), l.size]));
}

function midBucket(bestBid: number | undefined, bestAsk: number | undefined) {
  if (bestBid === undefined) return bestAsk;
  if (bestAsk === undefined) return bestBid;
  return Math.round((bestBid + bestAsk) / 2);
}

/** Top and bottom price buckets kept in place while the pointer is over the ladder. */
export type HeldRange = { top: number; bottom: number; step: number };
export const rangeOf = (rows: DomRow[], step: number): HeldRange => ({ top: bucketOf(rows[0].price, step), bottom: bucketOf(rows[rows.length - 1].price, step), step });

/**
 * Every `step` price from the deepest ask down to the deepest bid, capped around mid.
 * Levels must already be grouped to `step` (orderbook `groupLevels`), best first.
 * `held` keeps the rows where they are, so a click lands on the price it was aimed at; sizes stay live.
 */
export function buildLadder(bids: BookLevel[], asks: BookLevel[], step: number, held?: HeldRange | null): Ladder {
  const bestBid = bids[0] && bucketOf(bids[0].price, step);
  const bestAsk = asks[0] && bucketOf(asks[0].price, step);
  const mid = midBucket(bestBid, bestAsk);
  if (mid === undefined) return { rows: [], midIndex: 0 };

  const deepestAsk = asks.length ? bucketOf(asks[asks.length - 1].price, step) : mid;
  const deepestBid = bids.length ? bucketOf(bids[bids.length - 1].price, step) : mid;
  const range = held?.step === step ? held : undefined;
  const top = range?.top ?? Math.max(mid, Math.min(deepestAsk, mid + MAX_ROWS_EACH_SIDE));
  const bottom = range?.bottom ?? Math.min(mid, Math.max(deepestBid, mid - MAX_ROWS_EACH_SIDE));
  const bidSizes = sizesByBucket(bids, step);
  const askSizes = sizesByBucket(asks, step);

  const rows: DomRow[] = [];
  for (let n = top; n >= bottom; n--) {
    rows.push({ price: n * step, bid: bidSizes.get(n), ask: askSizes.get(n), isBestBid: n === bestBid, isBestAsk: n === bestAsk });
  }
  return { rows, midIndex: top - mid };
}

export function maxRowSize(rows: DomRow[]) {
  return rows.reduce((max, r) => Math.max(max, r.bid ?? 0, r.ask ?? 0), 0);
}

/** Own resting orders per ladder bucket (orders must be priced). */
export function ordersByBucket(orders: OpenOrder[], step: number): Map<number, OrdersAt> {
  const byBucket = new Map<number, OrdersAt>();
  for (const o of orders) {
    if (o.price === undefined) continue;
    const n = sideBucket(o.price, step, o.side);
    const at = byBucket.get(n) ?? { buy: 0, sell: 0, orders: [] };
    byBucket.set(n, { ...at, [o.side]: at[o.side] + o.size, orders: [...at.orders, o] });
  }
  return byBucket;
}

export function formatSizeDecimals(size: number) {
  if (size >= 1000) return 0;
  return size >= 1 ? 2 : 4;
}

/** 3500 → "3.50K"; below 1000 keeps size decimals. */
export function formatCompact(size: number) {
  const unit = COMPACT_UNITS.find(([threshold]) => size >= threshold);
  if (unit) return `${formatNumber(size / unit[0], 2)}${unit[1]}`;
  return formatNumber(size, formatSizeDecimals(size));
}
