import { expect, test } from "bun:test";
import type { Market } from "@/model";

globalThis.window ??= globalThis as never;
const { spotError, spotOrder, spotTwap, spending } = await import("./venueSpotOrder");
type SpotDraft = Parameters<typeof spotError>[0];

const market: Market = { id: "hyperliquid:@107", venue: "hyperliquid", kind: "spot", symbol: "@107", name: "HYPE/USDC", decimals: 3, tick: 0.001, lot: 0.01, minNotionalUsd: 10, isolatedOnly: false };
const balances = [
  { token: "USDC", total: 100, held: 40 },
  { token: "HYPE", total: 3, held: 1, symbol: "@107" },
];
const ctx = { market, taker: 20, balances };
const draft = (d: Partial<SpotDraft> = {}): SpotDraft => ({ side: "buy", type: "market", size: "2", limit: "", minutes: "30", randomize: false, ...d });

test("a buy spends dollars and a sell the coin, less what open orders hold", () => {
  expect(spending("buy", ctx)).toEqual({ token: "USDC", free: 60 });
  expect(spending("sell", ctx)).toEqual({ token: "HYPE", free: 2 });
  // not loaded: the venue decides
  expect(spending("buy", { market, taker: 20 }).free).toBeUndefined();
});

test("why a spot order can't go", () => {
  expect(spotError(draft(), ctx)).toBeNull();
  expect(spotError(draft({ size: "3.01" }), ctx)).toBe("Not enough USDC");
  expect(spotError(draft({ side: "sell", size: "2.5" }), ctx)).toBe("Not enough HYPE");
  expect(spotError(draft({ size: "0.4" }), ctx)).toBe("Minimum 0.5 HYPE ($10.00)");
  expect(spotError(draft({ type: "limit" }), ctx)).toBe("Enter a limit price");
  expect(spotError(draft({ type: "limit", limit: "19.0005" }), ctx)).toContain("multiple");
  expect(spotError(draft({ type: "twap", minutes: "4" }), ctx)).toContain("5 minutes");
});

test("a spot order carries nothing that only perps have", () => {
  const sell = spotOrder(draft({ side: "sell", type: "limit", limit: "21.5" }), market, "id");
  expect(sell).toEqual({ clientId: "id", symbol: "@107", side: "sell", kind: { type: "limit", price: "21.5", tif: "gtc" }, size: { unit: "base", value: "2" }, reduceOnly: false });
  expect(spotTwap(draft({ type: "twap" }), market)).not.toHaveProperty("leverage");
});
