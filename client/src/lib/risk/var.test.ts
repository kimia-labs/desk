import { expect, test } from "bun:test";
import type { Candle } from "@/model";
import type { Exposure } from "./exposure";
import { historicalVar, quantile } from "./var";

const DAY = 86_400;
const NOW = 1_750_000_000 + 3_600;
const TODAY = Math.floor(NOW / DAY) * DAY;

/** `simple[i]` = exp(r)−1 of the bar ending i+1 days after the first; bars end yesterday. */
function bars(simple: number[], volume = (_i: number) => 1): Candle[] {
  const start = TODAY - (simple.length + 1) * DAY;
  let close = 100;
  const out: Candle[] = [{ time: start, open: close, high: close, low: close, close, volume: volume(-1) }];
  simple.forEach((s, i) => {
    close *= 1 + s;
    out.push({ time: start + (i + 1) * DAY, open: close, high: close, low: close, close, volume: volume(i) });
  });
  return out;
}

const exp = (symbol: string, usd: number): Exposure => ({ market: { venue: "pacifica", symbol }, usd });
// A: 1000 × (k−45)/1000 over k = 0..89 (shuffled), B: 500 × 0.002 → L = k − 44, sorted −44..45.
const aMoves = Array.from({ length: 99 }, (_, i) => ((i * 37) % 90 - 45) / 1000);
const series = (a = bars(aMoves), b = bars(Array(99).fill(0.002))) => ({ "pacifica:A": a, "pacifica:B": b });
const exposures = [exp("A", 1000), exp("B", 500)];

test("type 7 quantile", () => {
  expect(quantile([3, 1, 2, 4], 0.5)).toBe(2.5);
  expect(quantile([5], 0.05)).toBe(5);
});

test("known answer: 2 assets, 100 days", () => {
  const r = historicalVar(exposures, series(), NOW);
  expect(r.scenarios).toBe(90);
  expect(r.var95).toBeCloseTo(39.55, 6);
  expect(r.var99).toBeCloseTo(43.11, 6);
  expect(r.es95).toBeCloseTo(42, 6);
  expect(r.coveredUsd).toBe(1500);
  expect(r.grossUsd).toBe(1500);
  expect(r.notEstimated).toEqual([]);
});

test("open bar is dropped", () => {
  const a = bars(aMoves);
  const last = a[a.length - 1];
  a.push({ ...last, time: TODAY, close: last.close / 10 });
  expect(historicalVar(exposures, series(a), NOW)).toEqual(historicalVar(exposures, series(), NOW));
});

test("zero-volume bar is a gap, not r = 0", () => {
  const gapped = bars(Array(99).fill(0.002), (i) => (i === 80 ? 0 : 1));
  // bar 80 kills the returns into and out of it
  expect(historicalVar(exposures, series(undefined, gapped), NOW).scenarios).toBe(88);
});

test("short history asset is left out and flagged", () => {
  const c = exp("C", -200);
  const r = historicalVar([...exposures, c], { ...series(), "pacifica:C": bars(Array(30).fill(0.01)) }, NOW);
  expect(r.notEstimated).toEqual([c]);
  expect(r.scenarios).toBe(90);
  expect(r.var95).toBeCloseTo(39.55, 6);
  expect(r.coveredUsd).toBe(1500);
  expect(r.grossUsd).toBe(1700);
});

test("stablecoins have r = 0 on every date without a series", () => {
  const usdc: Exposure = { market: { venue: "solana", symbol: "EPjFWdd5AufqSSqeM2qACyxTv7AWX2rdbVEjNxZr6TRq" }, usd: 5000 };
  const r = historicalVar([...exposures, usdc], series(), NOW);
  expect(r.scenarios).toBe(90);
  expect(r.var95).toBeCloseTo(39.55, 6);
  expect(r.coveredUsd).toBe(6500);
});
