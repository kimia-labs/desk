import { expect, test } from "bun:test";
import type { Market, Ticker } from "@/model";
import { screen, type Row } from "./rows";

const row = (symbol: string, last?: number, volume24h?: number): Row => ({
  market: { id: `pacifica:${symbol}`, venue: "pacifica", kind: "perp", symbol, name: `${symbol}-PERP`, decimals: 2, tick: 0.01 } as Market,
  ticker: last === undefined ? undefined : ({ marketId: `pacifica:${symbol}`, last, change24h: 0, volume24h, updatedAt: 0 } as Ticker),
});

test("sorts both ways, missing values last, filters by symbol", () => {
  const rows = [row("SOL", 100), row("BTC"), row("ETH", 3000)];
  expect(screen(rows, "", "last", true).map((r) => r.market.symbol)).toEqual(["ETH", "SOL", "BTC"]);
  expect(screen(rows, "", "last", false).map((r) => r.market.symbol)).toEqual(["SOL", "ETH", "BTC"]);
  expect(screen(rows, "", "symbol", false).map((r) => r.market.symbol)).toEqual(["BTC", "ETH", "SOL"]);
  const vol = [row("JUP", 1), row("SOL", 1, 5), row("ETH", 1, 9)];
  expect(screen(vol, "", "volume24h", false).map((r) => r.market.symbol)).toEqual(["SOL", "ETH", "JUP"]);
  expect(screen(rows, "so", "last", true).map((r) => r.market.symbol)).toEqual(["SOL"]);
});
