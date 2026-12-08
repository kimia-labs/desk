import { expect, test } from "bun:test";
import type { Ticker } from "@/model";
import { fundingApr, nextFundingAt } from "./fields";

const ticker = (patch: Partial<Ticker> = {}): Ticker => ({ marketId: "phoenix:SOL", last: 1, change24h: 0, updatedAt: 0, ...patch });

test("nextFundingAt prefers the venue schedule", () => {
  expect(nextFundingAt(ticker({ nextFundingAt: 123 }), 0)).toBe(123);
});

test("nextFundingAt falls back to the top of the next hour", () => {
  const now = new Date(2026, 0, 1, 10, 17, 30).getTime();
  expect(nextFundingAt(ticker(), now)).toBe(new Date(2026, 0, 1, 11, 0, 0).getTime());
});

test("fundingApr annualises hourly funding", () => {
  expect(fundingApr(0.0001)).toBeCloseTo(0.876);
  expect(fundingApr(undefined)).toBeUndefined();
});
