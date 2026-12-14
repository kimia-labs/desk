import type { Desk, LpPosition, MarketRef, WalletHoldings } from "@/model";

// Placeholder for slice #69 (var.ts, exposure.ts, stress.ts); pre-trade (#70) reads these signatures.

/** Signed USD delta of one position; `market` picks the return series (spot and LP legs: `solana` + mint). */
export type Exposure = { market: MarketRef; usd: number };

export type VarReport = {
  var95: number;
  var99: number;
  es95: number;
  /** USD gross the scenarios cover, of `grossUsd` */
  coveredUsd: number;
  grossUsd: number;
  scenarios: number;
  /** short history: left out of the VaR */
  notEstimated: Exposure[];
};

export type VarFn = (exposures: Exposure[]) => Promise<VarReport>;

/** Predictions are excluded (their max loss is reported apart). */
export function exposures(_input: { desk: Desk; holdings?: WalletHoldings; lp?: LpPosition[] }): Exposure[] {
  return [];
}

/** 1-day historical VaR, 95% primary, 99% shown. */
export const portfolioVar: VarFn = () => Promise.reject({ kind: "rejected", code: "not_built", message: "Risk is not built yet" });
