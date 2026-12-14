import { expect, test } from "bun:test";
import type { PoolInfo, SpotQuote } from "@/model";
import { rankPools, routedPx } from "./rank";

const pool = (address: string, priceUsd: number) => ({ address, priceUsd }) as PoolInfo;

test("ranks pools cheapest first with deviation from best", () => {
  const rows = rankPools([pool("a", 1.02), pool("b", 1), pool("dead", 0)]);
  expect(rows.map((r) => r.address)).toEqual(["b", "a"]);
  expect(rows[0].deviation).toBe(0);
  expect(rows[1].deviation).toBeCloseTo(0.02);
  expect(rankPools([])).toEqual([]);
});

test("routed price is USD paid per token", () => {
  expect(routedPx({ inUsd: 100, outAmount: 50 } as SpotQuote)).toBe(2);
});
