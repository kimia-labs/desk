import type { Trade } from "@/model";

/** Notional (USD) taker volume per time bucket; `cumDelta` = running buy − sell across the window. */
export type Bar = { start: number; buy: number; sell: number; cumDelta: number };

/**
 * Trades in `incoming` (store order: newest first) not yet in `history` (also newest first).
 * The store keeps trade objects by reference, so the previous newest marks where new ones end.
 */
export function freshTrades(incoming: Trade[], history: Trade[]): Trade[] {
  const seenAt = history.length ? incoming.indexOf(history[0]) : -1;
  return seenAt === -1 ? incoming : incoming.slice(0, seenAt);
}

/** Prepends fresh trades and drops anything older than `cutoff` or past `maxTrades`. */
export function appendHistory(history: Trade[], incoming: Trade[], cutoff: number, maxTrades: number): Trade[] {
  const fresh = freshTrades(incoming, history);
  if (!fresh.length) return history;
  return [...fresh, ...history].filter((t) => t.time >= cutoff).slice(0, maxTrades);
}

/** `count` consecutive buckets of `bucketMs`, the last one containing `now`; oldest first. */
export function bucketTrades(trades: Trade[], bucketMs: number, count: number, now: number): Bar[] {
  const firstStart = (Math.floor(now / bucketMs) - count + 1) * bucketMs;
  const bars: Bar[] = Array.from({ length: count }, (_, i) => ({ start: firstStart + i * bucketMs, buy: 0, sell: 0, cumDelta: 0 }));
  for (const t of trades) {
    const bar = bars[Math.floor((t.time - firstStart) / bucketMs)];
    if (!bar) continue;
    if (t.side === "buy") bar.buy += t.price * t.size;
    else bar.sell += t.price * t.size;
  }
  let delta = 0;
  for (const bar of bars) bar.cumDelta = delta += bar.buy - bar.sell;
  return bars;
}
