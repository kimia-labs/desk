import { expect, test } from "bun:test";
import { isCredited, stepAfterError } from "./funds";

test("deposit credited once most of the amount lands", () => {
  expect(isCredited("deposit", 30, 0, 29.9)).toBe(true);
  expect(isCredited("deposit", 30, 0, 10)).toBe(false);
  expect(isCredited("deposit", 30, 5, undefined)).toBe(false);
  // SOL deposit: 0.5 SOL at $200 = $100 of collateral
  expect(isCredited("deposit", 0.5, 0, 95, 200)).toBe(true);
  expect(isCredited("deposit", 0.5, 0, 50, 200)).toBe(false);
});

test("withdraw credited on any wallet rise (venue fee comes off)", () => {
  expect(isCredited("withdraw", 10, 30, 39)).toBe(true);
  expect(isCredited("withdraw", 10, 30, 30)).toBe(false);
});

test("errors map to steps; unknown never invites a retry", () => {
  expect(stepAfterError({ kind: "unknown", message: "x" }).step).toBe("unknown");
  expect(stepAfterError({ kind: "signer", message: "cancelled" }).step).toBe("form");
  expect(stepAfterError({ kind: "rejected", message: "Minimum deposit is 10 USDC" })).toEqual({ step: "failed", message: "Minimum deposit is 10 USDC" });
  expect(stepAfterError({ kind: "not_onboarded", message: "x" }).step).toBe("failed");
});
