import type { PoolTrade, Trade } from "@/model";

export const DEFAULT_MIN_USD = 25_000;

/** Whale when `usd ≥ max(minUsd, 1% × pool reserve)`. */
export const whaleThreshold = (minUsd: number, reserveUsd?: number) => Math.max(minUsd, (reserveUsd ?? 0) * 0.01);

export const tradeUsd = (t: Trade) => t.usd ?? t.price * t.size;

/** Stream prints (G2) and REST trades, whales only, one row per tx, newest first. */
export function mergeWhales(stream: Trade[], rest: PoolTrade[], pool: string, threshold: number): PoolTrade[] {
  const byTx = new Map<string, PoolTrade>();
  for (const t of stream) {
    if (!t.tx || tradeUsd(t) < threshold) continue;
    byTx.set(t.tx, { tx: t.tx, pool, side: t.side, priceUsd: t.price, amountBase: t.size, usd: tradeUsd(t), trader: t.trader ?? "", at: t.time });
  }
  for (const t of rest) if (t.usd >= threshold && !byTx.has(t.tx)) byTx.set(t.tx, t);
  return [...byTx.values()].sort((a, b) => b.at - a.at);
}
