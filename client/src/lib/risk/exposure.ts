import type { Desk, LpPosition, MarketRef, PoolInfo, WalletHoldings } from "@/model";

/** Signed USD delta of one asset; `market` picks the return series (spot and LP legs: `solana` + mint). */
export type Exposure = { market: MarketRef; usd: number; label?: string };

export const USDC_MINT = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
export const SOL_MINT = "So11111111111111111111111111111111111111112";
/** USDC, USDT, PYUSD: r = 0 on every date. */
export const STABLE_MINTS = new Set([
  USDC_MINT,
  "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
  "2b1kV6DkPAnxd5ixfnxCpjxmKwqjjaYmCZfHsFu24GXo",
]);

export const isStable = (e: Exposure) => e.market.venue === "solana" && STABLE_MINTS.has(e.market.symbol);
export const exposureKey = (m: MarketRef) => `${m.venue}:${m.symbol}`;

/** Perps, wallet spot and LP legs, merged per asset. Predictions are excluded (see `predictionMaxLoss`). */
export function exposures(input: { desk: Desk; holdings?: WalletHoldings; lp?: LpPosition[]; pools?: PoolInfo[] }): Exposure[] {
  const out: Exposure[] = [];
  const spot = (symbol: string, usd: number, label: string) => out.push({ market: { venue: "solana", symbol }, usd, label });
  for (const p of input.desk.venues.flatMap((v) => v.positions)) {
    if (p.kind === "perp") out.push({ market: { venue: p.venue, symbol: p.symbol }, usd: (p.side === "short" ? -1 : 1) * p.size * p.mark, label: p.symbol });
  }
  for (const h of input.holdings?.rows ?? []) if (h.valueUsd) spot(h.mint, h.valueUsd, h.symbol);
  for (const lp of input.lp ?? []) {
    const pool = input.pools?.find((p) => p.address === lp.pool);
    if (!pool) continue;
    if (pool.poolType === "cpmm") {
      spot(pool.baseMint, (lp.valueUsd ?? 0) / 2, pool.baseSymbol);
      spot(pool.quoteMint, (lp.valueUsd ?? 0) / 2, pool.quoteSymbol);
    } else spot(pool.baseMint, lp.amountBase * pool.priceUsd, pool.baseSymbol);
  }
  const merged = new Map<string, Exposure>();
  for (const e of out) {
    const k = exposureKey(e.market);
    const prev = merged.get(k);
    merged.set(k, prev ? { ...prev, usd: prev.usd + e.usd } : e);
  }
  return [...merged.values()];
}

export function concentration(exps: Exposure[]) {
  const net = exps.reduce((s, e) => s + e.usd, 0);
  const gross = exps.reduce((s, e) => s + Math.abs(e.usd), 0);
  const shares = exps.map((e) => (gross ? Math.abs(e.usd) / gross : 0));
  return { net, gross, top: Math.max(0, ...shares), hhi: shares.reduce((s, w) => s + w * w, 0) };
}

/** Prediction cost basis: the most each held outcome can lose. */
export const predictionMaxLoss = (desk: Desk) =>
  desk.venues.flatMap((v) => v.positions).reduce((s, p) => s + (p.kind === "prediction" ? p.size * p.entry : 0), 0);
