import { expect, test } from "bun:test";
import type { Trade } from "@/model";
import { appendHistory, bucketTrades, freshTrades } from "./buckets";

const trade = (time: number, side: Trade["side"], size = 1, price = 10): Trade => ({ time, side, size, price, liquidation: false });

test("bucketTrades sums notional per bucket, fills gaps, tracks cumulative delta", () => {
  const trades = [trade(500, "buy"), trade(900, "sell", 2), trade(2100, "buy", 3)];
  const bars = bucketTrades(trades, 1000, 3, 2500);
  expect(bars).toEqual([
    { start: 0, buy: 10, sell: 20, cumDelta: -10 },
    { start: 1000, buy: 0, sell: 0, cumDelta: -10 },
    { start: 2000, buy: 30, sell: 0, cumDelta: 20 },
  ]);
});

test("bucketTrades ignores trades outside the window", () => {
  const bars = bucketTrades([trade(-1, "buy"), trade(5000, "buy")], 1000, 2, 1500);
  expect(bars.every((b) => b.buy === 0)).toBe(true);
});

test("freshTrades takes only trades newer than the history head (by reference)", () => {
  const a = trade(1, "buy");
  const b = trade(2, "buy");
  const c = trade(3, "sell");
  expect(freshTrades([c, b, a], [b, a])).toEqual([c]);
  expect(freshTrades([c, b, a], [])).toEqual([c, b, a]);
  expect(freshTrades([c], [trade(0, "buy")])).toEqual([c]);
});

test("appendHistory keeps the same array when nothing is new, trims by age and count", () => {
  const a = trade(1, "buy");
  const history = [a];
  expect(appendHistory(history, [a], 0, 10)).toBe(history);
  const b = trade(5, "buy");
  const c = trade(6, "buy");
  expect(appendHistory(history, [c, b, a], 2, 10)).toEqual([c, b]);
  expect(appendHistory(history, [c, b, a], 0, 2)).toEqual([c, b]);
});
