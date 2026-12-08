import { expect, test } from "bun:test";
import { changeAbs, formatHms, headerTitle } from "./stats";

test("headerTitle quotes perps in USDC, keeps other names", () => {
  expect(headerTitle({ kind: "perp", symbol: "BTC", name: "BTC-PERP" })).toBe("BTC-USDC");
  expect(headerTitle({ kind: "prediction", symbol: "m1", name: "Will it rain?" })).toBe("Will it rain?");
});

test("changeAbs recovers the move from last and fraction", () => {
  expect(changeAbs(110, 0.1)).toBeCloseTo(10);
  expect(changeAbs(90, -0.1)).toBeCloseTo(-10);
});

test("formatHms pads and clamps", () => {
  expect(formatHms(3_723_000)).toBe("01:02:03");
  expect(formatHms(-5)).toBe("00:00:00");
});
