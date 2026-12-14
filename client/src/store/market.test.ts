import { expect, test } from "bun:test";
import type { Market } from "@/model";
import { DATA_VENUES, VENUES, searchMarkets } from "./market";

test("DATA_VENUES adds the solana data venue to the trading venues", () => {
  expect(DATA_VENUES).toEqual([...VENUES, "solana"]);
  expect(VENUES).not.toContain("solana");
});

const market = (symbol: string): Market => ({ id: `pacifica:${symbol}`, symbol, name: `${symbol}-PERP` }) as Market;
const symbols = (ms: Market[]) => ms.map((m) => m.symbol);

test("empty query keeps venue order up to the limit", () => {
  const ms = ["SOL", "BTC", "ETH"].map(market);
  expect(symbols(searchMarkets(ms, " ", 2))).toEqual(["SOL", "BTC"]);
});

test("ranks exact, then prefix, then substring; drops non-matches", () => {
  const ms = ["WSOL", "SOLANA", "BTC", "SOL"].map(market);
  expect(symbols(searchMarkets(ms, "Sol", 10))).toEqual(["SOL", "SOLANA", "WSOL"]);
  expect(symbols(searchMarkets(ms, "sol", 1))).toEqual(["SOL"]);
});
