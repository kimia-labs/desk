import { expect, test } from "bun:test";
import { isCredited, stepAfterError, watched } from "./funds";

test("a deposit is credited once about its size arrives, not before and not for other money", () => {
  const deposit = () => watched("pacifica", "deposit", 30, 5);
  expect(isCredited(deposit(), 35)).toBe(true);
  expect(isCredited(deposit(), 34.98)).toBe(true);
  expect(isCredited(deposit(), 15)).toBe(false);
  expect(isCredited(deposit(), 105)).toBe(false);
});

test("a withdrawal is what is left after the venue's fee; unrelated USDC is not it", () => {
  const out = watched("pacifica", "withdraw", 10, 30);
  expect(isCredited(out, 30)).toBe(false);
  expect(isCredited(out, 80)).toBe(false); // someone sent 50
  expect(isCredited(out, 89)).toBe(true); // 10 less the 1 USDC fee, on top of it
});

test("one arrival settles one of two equal moves", () => {
  const [a, b] = [watched("pacifica", "deposit", 20, 0), watched("pacifica", "deposit", 20, 0)];
  expect(isCredited(a, 20, [a, b])).toBe(true);
  expect(isCredited(b, 20, [b])).toBe(false);
  expect(isCredited(b, 40, [b])).toBe(true);
});

test("errors map to steps; unknown never invites a retry", () => {
  expect(stepAfterError({ kind: "unknown", message: "x" }).step).toBe("unknown");
  expect(stepAfterError({ kind: "signer", message: "cancelled" }).step).toBe("form");
  expect(stepAfterError({ kind: "rejected", message: "Minimum deposit is 10 USDC" })).toEqual({ step: "failed", message: "Minimum deposit is 10 USDC" });
  expect(stepAfterError({ kind: "not_onboarded", message: "x" }).step).toBe("failed");
});
