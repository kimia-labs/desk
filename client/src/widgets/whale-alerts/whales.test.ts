import { expect, test } from "bun:test";
import type { PoolTrade, Trade } from "@/model";
import { mergeWhales, tradeUsd, whaleThreshold } from "./whales";

const rest = (tx: string, usd: number, at: number): PoolTrade => ({
  tx, pool: "P", side: "buy", priceUsd: 1, amountBase: usd, usd, trader: "W", at,
});
const print = (tx: string, usd: number, time: number): Trade => ({
  price: 2, size: usd / 2, side: "sell", time, liquidation: false, usd, trader: "W", tx,
});

test("threshold is max(minUsd, 1% of pool reserve)", () => {
  expect(whaleThreshold(25_000)).toBe(25_000);
  expect(whaleThreshold(25_000, 1_000_000)).toBe(25_000);
  expect(whaleThreshold(25_000, 10_000_000)).toBe(100_000);
});

test("tradeUsd falls back to price x size", () => {
  expect(tradeUsd({ ...print("a", 10, 0), usd: undefined })).toBe(10);
});

test("merge keeps whales only, dedups stream vs REST by tx, newest first", () => {
  const rows = mergeWhales([print("a", 30_000, 3), print("b", 100, 4), print("c", 50_000, 1)], [rest("a", 30_000, 3), rest("d", 25_000, 2)], "P", 25_000);
  expect(rows.map((r) => r.tx)).toEqual(["a", "d", "c"]);
  expect(rows[0].side).toBe("sell");
  expect(rows[2]).toMatchObject({ pool: "P", priceUsd: 2, amountBase: 25_000, usd: 50_000, at: 1 });
});
