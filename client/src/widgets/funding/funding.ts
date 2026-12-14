import type { DerivTicker } from "@/model";

export const DEFAULT_SPLIT_APR = 0.2;

/** Contract symbol to its coin across venue formats ("SOL-PERP_USDC", "SOLUSDT" → "SOL"). */
export const coinOf = (symbol: string) =>
  symbol
    .toUpperCase()
    .split(/[-_/]/)[0]
    .replace(/(USDT|USDC|USD|PERP)$/, "");

/** One coin's perps, highest APR first; rows without funding last. */
export const fundingRows = (tickers: DerivTicker[], coin: string) =>
  tickers.filter((t) => coinOf(t.symbol) === coin.toUpperCase()).sort((a, b) => (b.fundingApr ?? -Infinity) - (a.fundingApr ?? -Infinity));

export function intervalLabel(t: DerivTicker): string {
  if (t.intervalHours === undefined || t.intervalSource === undefined) return "interval unknown";
  return `${t.intervalHours}h${t.intervalSource === "assumed" ? " assumed" : ""}`;
}

/** max − min APR over rows with a known interval; assumed or unknown rows never trigger alerts. */
export function splitApr(rows: DerivTicker[]): number | undefined {
  const aprs = rows.flatMap((r) => (r.fundingApr !== undefined && (r.intervalSource === "table" || r.intervalSource === "venue") ? [r.fundingApr] : []));
  return aprs.length > 1 ? Math.max(...aprs) - Math.min(...aprs) : undefined;
}
