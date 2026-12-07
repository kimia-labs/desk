import { expect, test } from "bun:test";
import { estLiq, marginFor } from "./orders";

test("liq and margin math", () => {
  expect(estLiq(200, "long", 5)).toBeCloseTo(161);
  expect(estLiq(200, "short", 5)).toBeCloseTo(239);
  expect(estLiq(100, "long", 1)).toBeCloseTo(0.5);
  expect(marginFor(300, 5)).toBe(60);
});
