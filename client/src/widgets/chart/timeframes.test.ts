import { expect, test } from "bun:test";
import { barStart, feedOf, foldBars, timeframeMs, withPart } from "./timeframes";

const MIN = 60_000;
const DAY = 86_400_000;
const bar = (time: number, open: number, high: number, low: number, close: number) => ({ time, open, high, low, close, volume: 1 });

test("a timeframe the venue doesn't serve comes from smaller candles", () => {
  expect(feedOf("3", "hyperliquid")).toEqual({ interval: "3m", ratio: 1 });
  expect(feedOf("3", "pacifica")).toEqual({ interval: "3m", ratio: 1 });
  expect(feedOf("3", "phoenix")).toEqual({ interval: "1m", ratio: 3 });
  expect(feedOf("30", "phoenix")).toEqual({ interval: "30m", ratio: 1 });
  expect(feedOf("30", "solana")).toEqual({ interval: "15m", ratio: 2 });
  expect(feedOf("30", "jupiter_predict")).toEqual({ interval: "15m", ratio: 2 });
  expect(feedOf("W", "hyperliquid")).toEqual({ interval: "1d", ratio: 7 });
  expect(feedOf("60", "phoenix")).toEqual({ interval: "1h", ratio: 1 });
  expect(feedOf("7", "phoenix")).toBeUndefined();
});

test("weeks start on Monday 00:00 UTC, smaller bars on their own multiple", () => {
  const week = timeframeMs("W")!;
  const monday = Date.UTC(2026, 11, 21);
  expect(barStart(Date.UTC(2026, 11, 23, 15), week)).toBe(monday);
  expect(barStart(monday, week)).toBe(monday);
  expect(barStart(monday - 1, week)).toBe(monday - week);
  expect(barStart(Date.UTC(2026, 11, 23, 15, 4), 3 * MIN)).toBe(Date.UTC(2026, 11, 23, 15, 3));
});

test("small bars fold into first open, extremes, last close and summed volume", () => {
  const t = 300 * MIN;
  const small = [bar(t, 10, 12, 9, 11), bar(t + MIN, 11, 15, 11, 14), bar(t + 2 * MIN, 14, 14, 8, 9), bar(t + 3 * MIN, 9, 10, 9, 10)];
  expect(foldBars(small, 3 * MIN)).toEqual([{ time: t, open: 10, high: 15, low: 8, close: 9, volume: 3 }, bar(t + 3 * MIN, 9, 10, 9, 10)]);
  const days = [0, 1, 6, 7].map((d) => bar(Date.UTC(2026, 11, 21) + d * DAY, 1, 1, 1, 1));
  expect(foldBars(days, 7 * DAY).map((b) => b.volume)).toEqual([3, 1]);
});

test("a live small candle replaces its older self, starts the next bar, and never reopens an old one", () => {
  const t = 300 * MIN;
  const parts = [bar(t, 10, 12, 9, 11), bar(t + MIN, 11, 11, 11, 11)];
  const updated = withPart(parts, bar(t + MIN, 11, 20, 11, 19), 3 * MIN);
  expect(foldBars(updated, 3 * MIN)).toEqual([{ time: t, open: 10, high: 20, low: 9, close: 19, volume: 2 }]);
  const next = bar(t + 3 * MIN, 19, 19, 19, 19);
  expect(withPart(updated, next, 3 * MIN)).toEqual([next]);
  expect(withPart([next], parts[0], 3 * MIN)).toEqual([next]);
});
