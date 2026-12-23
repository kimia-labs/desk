import { expect, test } from "bun:test";
import { defaultLimits, limitsOf } from "./limits";

test("going live has a venue stop unless the user clears it", () => {
  const form = defaultLimits(1000);
  expect(limitsOf(form, 10)?.stopLossPct).toBe(5);
  expect(limitsOf({ ...form, stopLossPct: "" }, 10)?.stopLossPct).toBeNull();
});
