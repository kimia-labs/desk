import type { DerivTicker, Ticker, Venue } from "@/model";

export const OWN_VENUES: Venue[] = ["pacifica", "phoenix", "hyperliquid"];

export type BasisRow = {
  exchange: string;
  symbol: string;
  perpPx: number;
  basisBps?: number;
  onchainBps?: number;
  fundingApr?: number;
};

/** (px − ref) / ref in bps; undefined without a usable ref. */
export const bps = (px: number, ref?: number) => (ref ? ((px - ref) / ref) * 1e4 : undefined);

/**
 * Both legs always come from one source: own venues from their ticker (mark, index), others from
 * one CoinGecko row (price, index). CoinGecko's `basisCg` is never used.
 */
export function basisRows(cg: DerivTicker[], own: { venue: Venue; symbol: string; ticker?: Ticker }[], spotPx?: number): BasisRow[] {
  const row = (t: Pick<DerivTicker, "exchange" | "symbol" | "fundingApr">, perpPx: number, indexPx?: number): BasisRow => ({
    exchange: t.exchange,
    symbol: t.symbol,
    perpPx,
    basisBps: bps(perpPx, indexPx),
    onchainBps: bps(perpPx, spotPx),
    fundingApr: t.fundingApr,
  });
  return [
    ...own.flatMap(({ venue, symbol, ticker }) => {
      const carry = cg.find((t) => t.exchange === venue)?.fundingApr;
      return ticker?.mark ? [row({ exchange: venue, symbol, fundingApr: carry }, ticker.mark, ticker.indexPrice)] : [];
    }),
    ...cg.filter((t) => !OWN_VENUES.includes(t.exchange as Venue)).map((t) => row(t, t.price, t.indexPrice)),
  ];
}

/** CoinGecko contract symbol to its coin ("SOLUSDT" → "SOL"); "1000BONK" stays apart (per-1000 price). */
export const baseOf = (symbol: string) => symbol.toUpperCase().replace(/[-_/]?(USDT|USDC|USD|PERP)$/, "");
