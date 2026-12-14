import { expect, test } from "bun:test";
import type { Candle } from "@/model";
import { avgDailyVolume, clAmounts, feeFrac, ilCpmm, ilRange, planPool, rank, shortHistory } from "./lp";

test("concentrated amounts: in range, and price clamped below the range", () => {
  const inRange = clAmounts(1, 2, 1, 4);
  expect(inRange.x).toBeCloseTo(Math.SQRT1_2 - 0.5);
  expect(inRange.y).toBeCloseTo(Math.SQRT2 - 1);
  expect(clAmounts(1, 0.5, 1, 4)).toEqual({ x: 0.5, y: 0 });
});

test("cpmm IL: k = 4 loses 20%, no move loses nothing", () => {
  expect(ilCpmm(4)).toBeCloseTo(-0.2);
  expect(ilCpmm(1)).toBe(0);
});

test("concentrated IL: symmetric in log price for a log-centred range", () => {
  expect(ilRange(1, 1.1, 1 / 1.3, 1.3)).toBeCloseTo(ilRange(1, 1 / 1.1, 1 / 1.3, 1.3));
  expect(ilRange(1, 1.1, 1 / 1.3, 1.3)).toBeLessThan(ilCpmm(1.1));
});

test("concentrated IL below the range: (P/Pa) V(Pa) / HODL(P)", () => {
  const [p0, p, pa, pb] = [1, 0.5, 0.8, 1.25];
  const a0 = clAmounts(1, p0, pa, pb);
  const aPa = clAmounts(1, pa, pa, pb);
  const ratio = ((p / pa) * (aPa.x * pa + aPa.y)) / (a0.x * p + a0.y);
  expect(ilRange(p0, p, pa, pb)).toBeCloseTo(ratio - 1);
});

test("fee percent arrives as a fraction; unknown fee falls back to an assumed dex default", () => {
  expect(feeFrac({ dex: "orca", feeFrac: 0.003 })).toEqual({ frac: 0.003, assumed: false });
  expect(feeFrac({ dex: "raydium" })).toEqual({ frac: 0.0025, assumed: true });
});

const hourly = (closes: number[], volume = 100): Candle[] =>
  closes.map((close, i) => ({ time: i * 3600, open: close, high: close, low: close, close, volume }));

test("average daily volume over the last 7 days, and short history flagged", () => {
  const week = hourly(Array(24 * 10).fill(1));
  expect(avgDailyVolume(week)).toBeCloseTo(2400);
  expect(shortHistory(week)).toBe(false);
  expect(shortHistory(hourly(Array(24 * 6).fill(1)))).toBe(true);
});

test("a more volatile pool ranks lower", () => {
  const wave = (amp: number) => Array.from({ length: 24 * 30 }, (_, i) => Math.exp(amp * Math.sin(i / 20)));
  const calm = { id: "calm", plan: planPool(wave(0.01), 1, 0.01)! };
  const wild = { id: "wild", plan: planPool(wave(0.4), 1, 0.01)! };
  expect(wild.plan.ilP5).toBeLessThan(calm.plan.ilP5);
  expect(rank([wild, calm]).map((r) => r.id)).toEqual(["calm", "wild"]);
});

test("concentrated plan scales pool fees by time in range; too little history gives no plan", () => {
  const closes = Array.from({ length: 24 * 10 }, (_, i) => (i % 48 < 24 ? 1 : 2));
  const cl = planPool(closes, 1, 0.01, 1.5)!;
  expect(cl.inRange).toBeGreaterThan(0);
  expect(cl.inRange).toBeLessThan(1);
  expect(cl.fees).toBeCloseTo(0.01 * cl.inRange);
  expect(cl.net).toBeCloseTo(cl.fees + cl.ilP50);
  expect(planPool([1, 1], 1, 0.01)).toBeUndefined();
});
