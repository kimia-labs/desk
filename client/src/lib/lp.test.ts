import { expect, test } from "bun:test";
import { clAmounts } from "./lp";

test("concentrated amounts: in range, and price clamped below the range", () => {
  const inRange = clAmounts(1, 2, 1, 4);
  expect(inRange.x).toBeCloseTo(Math.SQRT1_2 - 0.5);
  expect(inRange.y).toBeCloseTo(Math.SQRT2 - 1);
  expect(clAmounts(1, 0.5, 1, 4)).toEqual({ x: 0.5, y: 0 });
});
