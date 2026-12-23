import type { Candle, PoolInfo } from "@/model";

// IL, fees and the rolling-window LP planner (#84); risk (#69) reads `clAmounts` for LP exposure.

/** Concentrated-liquidity token amounts at price `p` for liquidity `l` on [pa, pb]; only the amounts clamp. */
export function clAmounts(l: number, p: number, pa: number, pb: number): { x: number; y: number } {
  const pc = Math.min(Math.max(p, pa), pb);
  return { x: l * (1 / Math.sqrt(pc) - 1 / Math.sqrt(pb)), y: l * (Math.sqrt(pc) - Math.sqrt(pa)) };
}

/** 50/50 constant product, `k = P1/P0`. */
export const ilCpmm = (k: number) => (2 * Math.sqrt(k)) / (1 + k) - 1;

/** Position on [pa, pb] opened at p0, against holding the opening amounts, at p1. */
export function ilRange(p0: number, p1: number, pa: number, pb: number): number {
  const a0 = clAmounts(1, p0, pa, pb);
  const a1 = clAmounts(1, p1, pa, pb);
  return (a1.x * p1 + a1.y) / (a0.x * p1 + a0.y) - 1;
}

const DEX_FEE: Record<string, number> = { raydium: 0.0025, orca: 0.003, meteora: 0.0025, pumpswap: 0.0025 };

/** Pool fee as a fraction; `assumed` when CoinGecko has none and a dex default stands in. */
export function feeFrac(pool: Pick<PoolInfo, "dex" | "feeFrac">): { frac: number; assumed: boolean } {
  if (pool.feeFrac !== undefined) return { frac: pool.feeFrac, assumed: false };
  return { frac: DEX_FEE[pool.dex] ?? 0.003, assumed: true };
}

const WEEK_BARS = 7 * 24;

/** USD per day over the last 7 days of 1h bars. */
export function avgDailyVolume(hourly: Candle[]): number {
  const last = hourly.slice(-WEEK_BARS);
  return last.length ? last.reduce((s, c) => s + c.volume, 0) / (last.length / 24) : 0;
}

export const shortHistory = (hourly: Candle[]) => hourly.length < WEEK_BARS;

export type PoolPlan = { ilP50: number; ilP5: number; fees: number; net: number; inRange: number };

const pct = (sorted: number[], q: number) => sorted[Math.floor(q * (sorted.length - 1))];

/**
 * Rolling `hDays` windows over 1h closes. `poolFees`: pool-wide fee return over the horizon.
 * `width` > 1 gives a concentrated range [P0/width, P0·width]; omitted means 50/50 CPMM.
 */
export function planPool(closes: number[], hDays: number, poolFees: number, width?: number): PoolPlan | undefined {
  const n = Math.round(hDays * 24);
  if (closes.length <= n) return undefined;
  const ils: number[] = [];
  let hours = 0;
  let inside = 0;
  for (let i = 0; i + n < closes.length; i++) {
    const p0 = closes[i];
    const p1 = closes[i + n];
    if (!width) {
      ils.push(ilCpmm(p1 / p0));
      continue;
    }
    const [pa, pb] = [p0 / width, p0 * width];
    ils.push(ilRange(p0, p1, pa, pb));
    for (let j = i + 1; j <= i + n; j++) {
      hours++;
      if (closes[j] >= pa && closes[j] <= pb) inside++;
    }
  }
  ils.sort((a, b) => a - b);
  const inRange = width ? inside / hours : 1;
  const fees = poolFees * inRange;
  const ilP50 = pct(ils, 0.5);
  return { ilP50, ilP5: pct(ils, 0.05), fees, net: fees + ilP50, inRange };
}

/** Best first by net p50 per unit of IL tail. */
export function rank<T extends { plan: PoolPlan }>(rows: T[]): T[] {
  const score = ({ plan }: T) => plan.net / (Math.abs(plan.ilP5) + 1e-4);
  return [...rows].sort((a, b) => score(b) - score(a));
}
