import { expect, test } from "bun:test";
import { fundingTicks, fundingBars } from "./fundingBars";

test("mixed signs: positive bars sit above zero, negative below", () => {
  const { bars, zeroY } = fundingBars([
    { time: 1, rate: 0.03 },
    { time: 2, rate: -0.01 },
  ]);
  expect(zeroY).toBeCloseTo(75);
  expect(bars[0]).toMatchObject({ y: 0, height: 75 });
  expect(bars[1].y).toBeCloseTo(75);
  expect(bars[1].height).toBeCloseTo(25);
  expect(bars[0].x + bars[0].width).toBeLessThan(bars[1].x);
});

test("all positive: zero line at the bottom", () => {
  expect(fundingBars([{ time: 1, rate: 0.01 }]).zeroY).toBe(100);
});

test("flat zero series does not divide by zero", () => {
  const { bars } = fundingBars([{ time: 1, rate: 0 }]);
  expect(bars[0].height).toBe(0);
});

test("axis ticks keep zero and drop labels that would overlap", () => {
  const at = (...rates: number[]) => fundingTicks(rates.map((rate, time) => ({ time, rate }))).map((t) => t.rate);
  expect(at(0.004, 0.002)).toEqual([0, 0.004, 0.002]);
  expect(at(0.004, -0.0001)).toEqual([0, 0.004, 0.002]);
  expect(at(0, 0)).toEqual([0]);
});
