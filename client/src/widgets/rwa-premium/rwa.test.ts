import { expect, test } from "bun:test";
import type { RwaQuote } from "@/model";
import { nyseOpen, premium, status, withPhoenix } from "./rwa";

const quote: RwaQuote = { rwaId: "tesla", name: "Tesla", assetType: "stock", mint: "m", tokenSymbol: "TSLAx", tokenPriceUsd: 101, refPriceUsd: 99, refSource: "cg_index", premium: 101 / 99 - 1 };

test("premium = token / ref − 1", () => {
  expect(premium(101, 100)).toBeCloseTo(0.01, 12);
  expect(premium(99, 100)).toBeCloseTo(-0.01, 12);
});

test("missing reference or token leaves premium n/a", () => {
  expect(premium(101, undefined)).toBeUndefined();
  expect(premium(undefined, 100)).toBeUndefined();
  expect(premium(101, 0)).toBeUndefined();
});

test("Phoenix index replaces the CoinGecko reference", () => {
  const q = withPhoenix(quote, 100);
  expect([q.refSource, q.refPriceUsd]).toEqual(["phoenix", 100]);
  expect(q.premium).toBeCloseTo(0.01, 12);
  expect(withPhoenix(quote, undefined)).toBe(quote);
});

test("NYSE calendar: open, before/after the bell, weekend, holiday", () => {
  expect(nyseOpen(new Date("2026-12-14T15:00:00Z"))).toBe(true); // Mon 10:00 EST
  expect(nyseOpen(new Date("2026-12-14T14:29:00Z"))).toBe(false); // 09:29
  expect(nyseOpen(new Date("2026-12-14T21:00:00Z"))).toBe(false); // 16:00
  expect(nyseOpen(new Date("2026-07-06T13:30:00Z"))).toBe(true); // Mon 09:30 EDT
  expect(nyseOpen(new Date("2026-12-12T16:00:00Z"))).toBe(false); // Saturday
  expect(nyseOpen(new Date("2026-12-25T16:00:00Z"))).toBe(false); // Christmas, a Friday
  expect(nyseOpen(new Date("2026-11-26T16:00:00Z"))).toBe(false); // Thanksgiving
});

test("commodity goes stale when its index stops moving", () => {
  const sat = new Date("2026-12-12T16:00:00Z");
  expect(status("stock", sat, [])).toBe("market closed");
  expect(status("commodity", sat, [4100, 4100])).toBe("open");
  expect(status("commodity", sat, [4100, 4100, 4100])).toBe("stale");
  expect(status("commodity", sat, [4100, 4101, 4100])).toBe("open");
});
