import { expect, test } from "bun:test";
import { DEFAULT_DRAFT, algoKind, draftError, formatDuration, isVenueTwap, ladderFor, placesAtPrice, previewRows, reviewLeverage, rungError, summarizeBatch, typedPriceWarning, type AdvancedDraft } from "./orderTypes";

const ctx = { venue: "pacifica" as const, size: 10, minOrder: 0.01, side: "buy" as const, last: 100 };
const draft = (patch: Partial<AdvancedDraft> = {}) => ({ ...DEFAULT_DRAFT, ...patch });

test("draftError: defaults pass for every algo type", () => {
  for (const t of ["twap", "chase_twap", "chase", "swarm"] as const) expect(draftError(t, draft(), ctx)).toBeNull();
  expect(draftError("scale_side", draft(), ctx)).toBeNull();
});

test("draftError: type-specific limits", () => {
  expect(draftError("stop_market", draft(), ctx)).toBe("Enter a trigger price");
  expect(draftError("stop_limit", draft({ trigger: "100" }), ctx)).toBe("Enter a limit price");
  expect(draftError("twap", draft({ minutes: "4" }), ctx)).toBe("Duration must be 5 minutes to 12 hours");
  expect(draftError("twap", draft({ minutes: "721" }), ctx)).toBe("Duration must be 5 minutes to 12 hours");
  expect(draftError("twap", draft({ lots: "2.5" }), ctx)).toBe("Slices must be 1 to 1000");
  expect(draftError("swarm", draft({ lots: "51" }), ctx)).toBe("Lots must be 1 to 50");
  expect(draftError("swarm", draft({ lots: "10" }), { ...ctx, size: 0.05 })).toBe("Each part would be below the minimum 0.01");
  expect(draftError("chase", draft({ chaseToPct: "0" }), ctx)).toBe("Chase To must be above 0 and at most 50%");
  expect(draftError("chase", draft({ chaseToPct: "0", untilFill: true }), ctx)).toBeNull();
  expect(draftError("chase_twap", draft({ chasePct: "0" }), ctx)).toBe("Chase duration must be 1 to 100% of the interval");
  expect(draftError("scale", draft({ lots: "1", priceA: "1", priceB: "2" }), ctx)).toBe("Orders must be 2 to 50");
  expect(draftError("scale", draft({ priceA: "1", priceB: "1" }), ctx)).toBe("Prices must differ");
  expect(draftError("scale_side", draft({ offsetPct: "10", rangePct: "85" }), ctx)).toBe("Range must be positive and offset + range at most 90%");
  expect(draftError("scale_side", draft({ priceShape: "cubic", priceSkew: "2" }), ctx)).toBe("Skew must be 0 to 1");
});

test("draftError: stops must trigger on the far side of the last price", () => {
  const sell = { ...ctx, side: "sell" as const };
  expect(draftError("stop_market", draft({ trigger: "99" }), ctx)).toBe("Trigger must be above the last price");
  expect(draftError("stop_market", draft({ trigger: "100" }), ctx)).toBe("Trigger must be above the last price");
  expect(draftError("stop_market", draft({ trigger: "101" }), ctx)).toBeNull();
  expect(draftError("stop_market", draft({ trigger: "101" }), sell)).toBe("Trigger must be below the last price");
  expect(draftError("stop_market", draft({ trigger: "99" }), sell)).toBeNull();
  expect(draftError("stop_market", draft({ trigger: "101" }), { ...ctx, last: 0 })).toBe("Waiting for the last price");
  expect(draftError("stop_limit", draft({ trigger: "101", stopLimit: "100" }), ctx)).toBe("Limit must be at or above the trigger");
  expect(draftError("stop_limit", draft({ trigger: "101", stopLimit: "101.5" }), ctx)).toBeNull();
  expect(draftError("stop_limit", draft({ trigger: "99", stopLimit: "99.5" }), sell)).toBe("Limit must be at or below the trigger");
});

test("rungError: every Scale rung meets the minimum", () => {
  const p = { side: "buy" as const, size: 1, quote: 100, tick: 0.01, lot: 0.01, minOrder: 0.01, venue: "pacifica" as const };
  const starved = ladderFor("scale", draft({ lots: "10", priceA: "90", priceB: "95", sizeShape: "exponential", sizeSkew: "1" }), p);
  expect(starved.some((r) => r.size < 0.01)).toBe(true);
  expect(rungError(starved, 0.01)).toContain("below the minimum 0.01");
  expect(rungError(ladderFor("scale", draft({ lots: "2", priceA: "90", priceB: "95" }), p), 0.01)).toBeNull();
});

test("reviewLeverage: algos never borrow the ticket's leverage", () => {
  expect(reviewLeverage("twap", 20, undefined)).toBe(1);
  expect(reviewLeverage("scale_side", 20, 10)).toBe(10);
  expect(reviewLeverage("limit", 20, 10)).toBe(20);
});

test("algoKind: wire shapes in bps, seconds and integer counts", () => {
  expect(algoKind("twap", draft({ jitter: true }))).toEqual({ type: "twap", schedule: { durationSecs: 600, slices: 10, jitterPct: 20, irregular: false }, slice: "market" });
  expect(algoKind("chase", draft())).toEqual({ type: "chase", maxDistanceBps: 50, timeoutSecs: null });
  expect(algoKind("chase", draft({ untilFill: true, chaseTimeoutSecs: "30" }))).toEqual({ type: "chase", maxDistanceBps: null, timeoutSecs: 30 });
  expect(algoKind("chase_twap", draft())).toMatchObject({ type: "chase_twap", chasePct: 50, fallback: "market", maxDistanceBps: 50 });
  expect(algoKind("swarm", draft({ irregular: true }))).toEqual({ type: "swarm", lots: 10, irregular: true });
  expect(algoKind("scale_side", draft())).toMatchObject({ type: "scale_side", orders: 10, offsetBps: 25, rangeBps: 100, postOnly: false });
  expect(() => algoKind("limit", draft())).toThrow();
});

test("ladderFor: Scale between the typed prices, Scale Side off the quote", () => {
  const p = { side: "buy" as const, size: 1, quote: 100, tick: 0.01, lot: 0.01, minOrder: 0.01, venue: "pacifica" as const };
  const scale = ladderFor("scale", draft({ lots: "2", priceA: "90", priceB: "95" }), p);
  expect(scale).toEqual([
    { price: 90, size: 0.5 },
    { price: 95, size: 0.5 },
  ]);
  expect(ladderFor("scale_side", draft({ lots: "2", offsetPct: "1", rangePct: "1" }), p).map((r) => r.price)).toEqual([99, 98]);
  expect(ladderFor("scale", draft({ priceA: "" }), p)).toEqual([]);
  expect(ladderFor("twap", draft(), p)).toEqual([]);
});

test("previewRows: TWAP slices and interval, chase limit", () => {
  const p = { size: 1, lot: 0.01, quote: 100, side: "buy" as const, symbol: "SOL", decimals: 2 };
  expect(previewRows("twap", draft(), p)).toEqual([
    ["Slices", "10 × 0.1 SOL"],
    ["Every", "1m"],
  ]);
  expect(previewRows("chase_twap", draft({ minutes: "5" }), p)[2]).toEqual(["Chase each", "15s"]);
  expect(previewRows("chase", draft(), p)).toEqual([["Chase to", "100.50"]]);
  expect(previewRows("chase", draft(), { ...p, side: "sell" })).toEqual([["Chase to", "99.50"]]);
});

test("formatDuration", () => {
  expect(formatDuration(45)).toBe("45s");
  expect(formatDuration(90)).toBe("1m 30s");
  expect(formatDuration(120)).toBe("2m");
});

test("summarizeBatch: placed, failed, unknown ids", () => {
  const ok = { clientId: "a", venueOrderId: "1", status: "open" as const, filledSize: 0, avgPrice: null, txSignature: null, message: null };
  const s = summarizeBatch(
    [{ result: ok }, { error: { kind: "unknown", message: "?" } }, { error: { kind: "rejected", message: "post only" } }, { result: { ...ok, status: "rejected", message: "no" } }],
    ["a", "b", "c", "d"],
  );
  expect(s).toEqual({ placed: 1, failed: 2, unknownIds: ["b"], firstError: { kind: "rejected", message: "post only" } });
});

test("typedPriceWarning: limit, both scale ends, stop triggers and the limit behind them", () => {
  const p = { side: "buy" as const, limitPrice: 1500, taker: 150, last: 150 };
  expect(typedPriceWarning("limit", draft(), p)).toBe("Price is 900.0% above the market");
  expect(typedPriceWarning("click", draft(), { ...p, limitPrice: 149 })).toBeNull();
  expect(typedPriceWarning("market", draft(), p)).toBeNull();
  expect(typedPriceWarning("scale", draft({ priceA: "145", priceB: "14.5" }), p)).toBe("Price is 90.3% below the market");
  expect(typedPriceWarning("scale", draft({ priceA: "145", priceB: "149" }), p)).toBeNull();
  // a buy stop waits above the market: only the distance counts
  expect(typedPriceWarning("stop_market", draft({ trigger: "160" }), p)).toBeNull();
  expect(typedPriceWarning("stop_market", draft({ trigger: "1600" }), p)).toBe("Trigger is 966.7% above the market");
  expect(typedPriceWarning("stop_limit", draft({ trigger: "160", stopLimit: "162" }), p)).toBeNull();
  expect(typedPriceWarning("stop_limit", draft({ trigger: "160", stopLimit: "190" }), p)).toBe("Limit is 18.8% above the trigger");
});

test("a book click never places an order, not even in Click mode", () => {
  expect([placesAtPrice("click", false), placesAtPrice("limit", true), placesAtPrice("click", true)]).toEqual([false, false, true]);
});

test("a TWAP the venue runs has its own limits, and only Hyperliquid has one", () => {
  const hl = { ...ctx, venue: "hyperliquid" as const };
  const own = (minutes: string) => draft({ runBy: "venue", minutes, lots: "2.5" });
  expect(draftError("twap", own("1440"), hl)).toBeNull();
  for (const bad of ["4", "1441", "7.5", ""]) expect(draftError("twap", own(bad), hl)).toBe("Duration must be 5 minutes to 24 hours, whole minutes");
  // the choice stays in the draft when the market changes: elsewhere Desk runs it
  expect(isVenueTwap("twap", own("30"), "pacifica")).toBe(false);
  expect(isVenueTwap("chase_twap", own("30"), "hyperliquid")).toBe(false);
  expect(draftError("twap", own("30"), ctx)).toBe("Slices must be 1 to 1000");
});
