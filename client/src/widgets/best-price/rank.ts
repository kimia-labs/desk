import type { PoolInfo, SpotQuote } from "@/model";

export type PoolRow = PoolInfo & { deviation: number };

/** Priced pools, cheapest first; `deviation` = (price − best) / best. */
export function rankPools(pools: PoolInfo[]): PoolRow[] {
  const priced = pools.filter((p) => p.priceUsd > 0);
  const best = Math.min(...priced.map((p) => p.priceUsd));
  return priced.map((p) => ({ ...p, deviation: (p.priceUsd - best) / best })).sort((a, b) => a.deviation - b.deviation);
}

/** USD paid per token on Jupiter's routed buy. */
export const routedPx = (q: SpotQuote) => q.inUsd / q.outAmount;
