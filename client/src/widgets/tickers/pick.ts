import type { Market, MarketRef, Ticker } from "@/model";

export const TOP_COUNT = 12;

const volumeOf = (tickers: Record<string, Ticker>, m: Market) => tickers[m.id]?.volume24h ?? -1;

/** Configured markets in order; none configured → top perps by 24h volume, one venue per coin. */
export function tickerMarkets(markets: Market[], tickers: Record<string, Ticker>, refs: MarketRef[], count = TOP_COUNT): Market[] {
  if (refs.length) return refs.flatMap((r) => markets.filter((m) => m.venue === r.venue && m.symbol === r.symbol));
  const byVolume = markets.filter((m) => m.kind === "perp").sort((a, b) => volumeOf(tickers, b) - volumeOf(tickers, a));
  const seen = new Set<string>();
  return byVolume.filter((m) => !seen.has(m.symbol) && seen.add(m.symbol)).slice(0, count);
}
