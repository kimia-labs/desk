import { expect, test } from "bun:test";
import type { Market, Ticker, Venue } from "@/model";
import { tickerMarkets } from "./pick";

const market = (symbol: string, venue: Venue = "phoenix", kind: Market["kind"] = "perp"): Market => ({
  id: `${venue}:${symbol}`,
  venue,
  kind,
  symbol,
  name: symbol,
  decimals: 2,
  tick: 0.01,
  isolatedOnly: false,
});
const ticker = (marketId: string, volume24h?: number): Ticker => ({ marketId, last: 1, change24h: 0, updatedAt: 0, volume24h });

const markets = [market("SOL"), market("SOL", "pacifica"), market("BTC", "pacifica"), market("ETH"), market("Q1", "jupiter_predict", "prediction")];
const tickers = Object.fromEntries(
  [ticker("phoenix:SOL", 5), ticker("pacifica:SOL", 9), ticker("pacifica:BTC", 20), ticker("jupiter_predict:Q1", 99)].map((t) => [t.marketId, t]),
);

test("default: perps by volume, one venue per coin, unknown volume last", () => {
  expect(tickerMarkets(markets, tickers, []).map((m) => m.id)).toEqual(["pacifica:BTC", "pacifica:SOL", "phoenix:ETH"]);
  expect(tickerMarkets(markets, tickers, [], 1).map((m) => m.id)).toEqual(["pacifica:BTC"]);
});

test("configured refs win, in order, unknown ones dropped", () => {
  const refs = [{ symbol: "ETH", venue: "phoenix" as const }, { symbol: "NOPE", venue: "phoenix" as const }, { symbol: "SOL", venue: "phoenix" as const }];
  expect(tickerMarkets(markets, tickers, refs).map((m) => m.id)).toEqual(["phoenix:ETH", "phoenix:SOL"]);
});
