import { expect, test } from "bun:test";
import { MAX_HISTORY_BARS, candleWins, deeperBars, gapFillers, tickBar } from "./provider";

test("panning to the oldest bar deepens history until the venue runs out", () => {
  const H = 3_600_000;
  const now = 1_000 * H;
  const h500 = { oldestMs: now - 500 * H, requestedFromMs: now - 500 * H };
  const view = (fromBarsAgo: number) => ({ from: now - fromBarsAgo * H, to: now - (fromBarsAgo - 100) * H });
  expect(deeperBars(view(200), h500, H, now)).toBeNull(); // far from the edge
  expect(deeperBars(view(495), h500, H, now)).toBe(1000); // at the edge: double
  // asked 1000 back, venue started 700 back: listing start, stop
  expect(deeperBars(view(700), { oldestMs: now - 700 * H, requestedFromMs: now - 1000 * H }, H, now)).toBeNull();
  const deep = { oldestMs: now - 6000 * H, requestedFromMs: now - 6000 * H };
  expect(deeperBars(view(6000), deep, H, now)).toBe(MAX_HISTORY_BARS); // capped
  expect(deeperBars(view(500), undefined, H, now)).toBeNull();
});

const MIN = 60_000;
const bar = (time: number, o: number, h: number, l: number, c: number) => ({ time, open: o, high: h, low: l, close: c, volume: 5 });

test("a tick moves the forming bar's close, high and low", () => {
  const b = bar(MIN, 10, 12, 9, 11);
  expect(tickBar(b, 13, MIN + 30_000, MIN)).toEqual(bar(MIN, 10, 13, 9, 13));
  expect(tickBar(b, 8, MIN + 30_000, MIN)).toEqual(bar(MIN, 10, 12, 8, 8));
});

test("a tick past the bar opens the next one at the previous close", () => {
  expect(tickBar(bar(MIN, 10, 12, 9, 11), 12, 2 * MIN + 1, MIN)).toEqual({ time: 2 * MIN, open: 11, high: 12, low: 11, close: 12, volume: 0 });
  expect(tickBar(undefined, 7, 2 * MIN + 1, MIN)).toEqual({ time: 2 * MIN, open: 7, high: 7, low: 7, close: 7, volume: 0 });
});

test("gapFillers adds one flat bar per skipped interval at the previous close", () => {
  const prev = bar(MIN, 10, 12, 9, 11);
  const flat = (time: number) => ({ time, open: 11, high: 11, low: 11, close: 11, volume: 0 });
  expect(gapFillers(prev, 4 * MIN, MIN)).toEqual([flat(2 * MIN), flat(3 * MIN)]);
  expect(gapFillers(prev, 2 * MIN, MIN)).toEqual([]);
  expect(gapFillers(prev, MIN, MIN)).toEqual([]);
  expect(gapFillers(undefined, 4 * MIN, MIN)).toEqual([]);
});

test("venue candles win unless they are for an older bar", () => {
  const forming = bar(2 * MIN, 1, 1, 1, 1);
  expect(candleWins(forming, bar(2 * MIN, 2, 2, 2, 2))).toBe(true);
  expect(candleWins(forming, bar(MIN, 2, 2, 2, 2))).toBe(false);
  expect(candleWins(undefined, bar(MIN, 2, 2, 2, 2))).toBe(true);
});
