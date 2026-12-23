import { describe, expect, test } from "bun:test";
import type { EquityPoint } from "@/gen";
import { equityPaths, maskAmount, rangeStart, returnFraction } from "./portfolioMath";

const point = (time: number, totalEquityUsd: number): EquityPoint => ({ time, totalEquityUsd, uPnl: 0, venues: [] });

describe("returnFraction", () => {
  test("uPnL over equity before PnL", () => expect(returnFraction(110, 10)).toBeCloseTo(0.1));
  test("null with no cost basis", () => expect(returnFraction(0, 0)).toBeNull());
});

test("maskAmount hides only when asked", () => {
  expect(maskAmount("$5.00", true)).toBe("••••");
  expect(maskAmount("$5.00", false)).toBe("$5.00");
});

test("rangeStart", () => {
  expect(rangeStart("24h", 100_000_000)).toBe(100_000_000 - 86_400_000);
  expect(rangeStart("All", 100_000_000)).toBe(0);
});

describe("equityPaths", () => {
  test("null under two points", () => {
    expect(equityPaths([], 100, 50)).toBeNull();
    expect(equityPaths([point(0, 1)], 100, 50)).toBeNull();
  });

  test("scales low to bottom, high to top", () => {
    const paths = equityPaths([point(0, 10), point(5, 20), point(10, 15)], 100, 50);
    expect(paths?.line).toBe("M0,50L50,0L100,25");
    expect(paths?.area).toBe("M0,50L50,0L100,25L100,50L0,50Z");
    expect(paths?.min).toBe(10);
    expect(paths?.max).toBe(20);
  });

  test("only a bridge through the time Desk was closed", () => {
    const m = 60_000;
    const paths = equityPaths([point(0, 10), point(5 * m, 20), point(95 * m, 10), point(100 * m, 20)], 100, 50);
    expect(paths?.line).toBe("M0,50L5,0M95,50L100,0");
    expect(paths?.area).toBe("M0,50L5,0L95,50L100,0L100,50L0,50Z");
    expect(paths?.bridge).toBe("M5,0L95,50");
    expect(paths?.gaps).toBe(1);
  });

  test("flat equity draws a centred line", () => {
    expect(equityPaths([point(0, 7), point(1, 7)], 100, 50)?.line).toBe("M0,25L100,25");
  });
});
