import type { Trade } from "@/model";
import { sideBucket } from "./ladder";

export type Traded = { bought: number; sold: number };

/** Prints since the widget opened. `seen` = keys of the store's current window (dedupe). */
export type TradeSession = {
  openedAt: number;
  seen: Set<string>;
  byPrice: Map<number, Traded>;
  volume: number;
  /** bought − sold */
  delta: number;
  high?: number;
  low?: number;
};

const NO_TRADES: Traded = { bought: 0, sold: 0 };

export const startSession = (openedAt: number): TradeSession => ({ openedAt, seen: new Set(), byPrice: new Map(), volume: 0, delta: 0 });

/**
 * Stable key per print. Trades carry no id, so identical prints are told apart by occurrence,
 * counted from the oldest (newest-first store prepends, so older keys don't shift).
 */
export function tradeKeys(trades: Trade[]): string[] {
  const counts = new Map<string, number>();
  const keys: string[] = new Array(trades.length);
  for (let i = trades.length - 1; i >= 0; i--) {
    const t = trades[i];
    const base = `${t.time}|${t.price}|${t.size}|${t.side}`;
    const n = counts.get(base) ?? 0;
    counts.set(base, n + 1);
    keys[i] = `${base}|${n}`;
  }
  return keys;
}

function bump(map: Map<number, Traded>, key: number, field: keyof Traded, size: number) {
  const at = map.get(key) ?? NO_TRADES;
  map.set(key, { ...at, [field]: at[field] + size });
}

const fieldOf = (t: Trade): keyof Traded => (t.side === "buy" ? "bought" : "sold");

/** Folds the store's trade window (newest first) in: unseen prints at/after openedAt count once. */
export function foldTrades(session: TradeSession, trades: Trade[]): TradeSession {
  const keys = tradeKeys(trades);
  const fresh = trades.filter((t, i) => !session.seen.has(keys[i]) && t.time >= session.openedAt);
  const next = { ...session, seen: new Set(keys) };
  if (fresh.length === 0) return next;
  const byPrice = new Map(session.byPrice);
  fresh.forEach((t) => bump(byPrice, t.price, fieldOf(t), t.size));
  const prices = fresh.map((t) => t.price);
  return {
    ...next,
    byPrice,
    volume: fresh.reduce((sum, t) => sum + t.size, session.volume),
    delta: fresh.reduce((sum, t) => sum + (t.side === "buy" ? t.size : -t.size), session.delta),
    high: Math.max(session.high ?? -Infinity, ...prices),
    low: Math.min(session.low ?? Infinity, ...prices),
  };
}

/** Per ladder bucket: sells hit bids (round down), buys lift asks (round up), like groupLevels. */
export function tradedByBucket(byPrice: Map<number, Traded>, step: number): Map<number, Traded> {
  const buckets = new Map<number, Traded>();
  for (const [price, { bought, sold }] of byPrice) {
    bump(buckets, sideBucket(price, step, "sell"), "bought", bought);
    bump(buckets, sideBucket(price, step, "buy"), "sold", sold);
  }
  return buckets;
}

export function maxTraded(traded: Iterable<Traded | undefined>) {
  let max = 0;
  for (const t of traded) if (t) max = Math.max(max, t.bought, t.sold);
  return max;
}
