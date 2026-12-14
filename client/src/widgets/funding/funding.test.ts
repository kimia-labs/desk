import { expect, test } from "bun:test";
import type { DerivTicker } from "@/model";
import { coinOf, fundingRows, intervalLabel, splitApr } from "./funding";

const row = (exchange: string, symbol: string, fundingApr?: number, extra: Partial<DerivTicker> = {}): DerivTicker => ({
  exchange,
  symbol,
  price: 1,
  fundingApr,
  intervalHours: 1,
  intervalSource: "table",
  ...extra,
});

test("coinOf strips quote and contract suffixes", () => {
  expect(["SOL-PERP_USDC", "SOL-USD", "SOLUSDT", "SOL-USDT-SWAP", "SOL/USD[USDC-USDC]", "sol"].map(coinOf)).toEqual(Array(6).fill("SOL"));
  expect(coinOf("1000BONKUSDT")).toBe("1000BONK");
});

test("fundingRows keeps the coin, highest APR first, no-funding rows last", () => {
  const rows = fundingRows([row("a", "SOLUSDT", 0.1), row("b", "ETHUSDT", 0.9), row("c", "SOL-USD"), row("d", "SOL-PERP_USDC", 0.3)], "SOL");
  expect(rows.map((r) => r.exchange)).toEqual(["d", "a", "c"]);
});

test("intervalLabel marks assumed and unknown intervals", () => {
  expect(intervalLabel(row("a", "X", 0.1))).toBe("1h");
  expect(intervalLabel(row("a", "X", 0.1, { intervalHours: 8, intervalSource: "assumed" }))).toBe("8h assumed");
  expect(intervalLabel(row("a", "X", undefined, { intervalHours: undefined, intervalSource: undefined }))).toBe("interval unknown");
});

test("splitApr ignores assumed and unknown rows", () => {
  const rows = [
    row("a", "SOL", 0.1),
    row("b", "SOL", 0.4),
    row("c", "SOL", 2, { intervalHours: 8, intervalSource: "assumed" }),
    row("d", "SOL", undefined, { intervalSource: undefined }),
  ];
  expect(splitApr(rows)).toBeCloseTo(0.3);
  expect(splitApr(rows.slice(1))).toBeUndefined();
});
