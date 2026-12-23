import { expect, test } from "bun:test";
import { marginNote, sizeByRisk } from "./riskSize";

const base = { draft: { input: "100", unit: "usd" as const }, equityUsd: 5000, entry: 100, stop: 95, lot: 0.01, feeRate: 0, symbol: "SOL" };

test("the size loses at most the risk at the stop, both fees counted, rounded down to the lot", () => {
  expect(sizeByRisk(base)).toEqual({ size: 20, riskUsd: 100, problem: null });
  expect(sizeByRisk({ ...base, draft: { input: "1", unit: "pct" } })).toEqual({ size: 10, riskUsd: 50, problem: null });
  const feeRate = 0.0005;
  const { size } = sizeByRisk({ ...base, feeRate });
  const loss = (s: number) => s * 5 + s * feeRate * (100 + 95);
  expect(size).toBe(19.61);
  expect(loss(size)).toBeLessThanOrEqual(100);
  expect(loss(size + 0.01)).toBeGreaterThan(100);
});

test("no size says why", () => {
  const why = (p: Partial<Parameters<typeof sizeByRisk>[0]>) => sizeByRisk({ ...base, ...p }).problem;
  expect(why({ draft: { input: "", unit: "usd" } })).toBe("Enter what you risk");
  expect(why({ draft: { input: "101", unit: "pct" } })).toBe("Risk must be at most 100%");
  expect(why({ draft: { input: "1", unit: "pct" }, equityUsd: undefined })).toContain("isn't known");
  expect(why({ stop: undefined })).toBe("Enter a stop price");
  expect(why({ stop: 100 })).toBe("The stop is at the entry price");
  expect(why({ lot: 100 })).toContain("too little");
});

test("a size the account can't carry says so", () => {
  expect(marginNote(500, 400, 5)).toBe("Needs $500.00 margin at 5x, $400.00 available. Risk less or raise the leverage");
  expect(marginNote(400, 400, 5)).toBeNull();
  expect(marginNote(400, undefined, 5)).toBeNull();
});
