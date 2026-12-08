import { expect, test } from "bun:test";
import type { Trade } from "@/model";
import { foldTrades, maxTraded, startSession, tradedByBucket, tradeKeys } from "./volumeAtPrice";

const OPEN = 1_000;
const trade = (time: number, price: number, size: number, side: "buy" | "sell"): Trade => ({ time, price, size, side, liquidation: false });

test("prints before the widget opened don't count", () => {
  const s = foldTrades(startSession(OPEN), [trade(OPEN - 1, 10, 5, "buy")]);
  expect(s.volume).toBe(0);
  expect(s.byPrice.size).toBe(0);
});

test("the same window folded twice counts once; new prints add on top", () => {
  const first = [trade(OPEN + 2, 11, 1, "sell"), trade(OPEN + 1, 10, 2, "buy")];
  let s = foldTrades(startSession(OPEN), first);
  s = foldTrades(s, first);
  s = foldTrades(s, [trade(OPEN + 3, 10, 4, "buy"), ...first]);
  expect(s.byPrice.get(10)).toEqual({ bought: 6, sold: 0 });
  expect(s.byPrice.get(11)).toEqual({ bought: 0, sold: 1 });
  expect(s.volume).toBe(7);
  expect(s.delta).toBe(5);
  expect([s.high, s.low]).toEqual([11, 10]);
});

test("identical prints are distinct, and keep their keys when a newer twin arrives", () => {
  const a = trade(OPEN, 10, 1, "buy");
  let s = foldTrades(startSession(OPEN), [a, { ...a }]);
  expect(s.volume).toBe(2);
  s = foldTrades(s, [{ ...a }, a, { ...a }]);
  expect(s.volume).toBe(3);
  expect(tradeKeys([a, { ...a }])).toEqual([`${OPEN}|10|1|buy|1`, `${OPEN}|10|1|buy|0`]);
});

test("buckets: sells round down (bid side), buys round up (ask side)", () => {
  const s = foldTrades(startSession(OPEN), [trade(OPEN, 10.3, 1, "sell"), trade(OPEN, 10.3, 2, "buy")]);
  const buckets = tradedByBucket(s.byPrice, 1);
  expect(buckets.get(10)?.sold).toBe(1);
  expect(buckets.get(11)?.bought).toBe(2);
  expect(maxTraded(buckets.values())).toBe(2);
  expect(maxTraded([undefined])).toBe(0);
});
