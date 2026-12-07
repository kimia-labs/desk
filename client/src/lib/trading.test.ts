import { expect, test } from "bun:test";
import { decimal, estLiq, marginFor, stepDecimals } from "./trading";

test("liq and margin math", () => {
  expect(estLiq(200, "long", 5)).toBeCloseTo(161);
  expect(estLiq(200, "short", 5)).toBeCloseTo(239);
  expect(estLiq(100, "long", 1)).toBeCloseTo(0.5);
  expect(marginFor(300, 5)).toBe(60);
});

test("wire decimals", () => {
  expect(decimal(196.6149, 2)).toBe("196.61");
  expect(decimal(0.1 + 0.2, 6)).toBe("0.3");
  expect(stepDecimals(0.001, 6)).toBe(3);
  expect(stepDecimals(1e-7, 6)).toBe(7);
  expect(stepDecimals(undefined, 6)).toBe(6);
});
