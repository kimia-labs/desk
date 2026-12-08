import { expect, test } from "bun:test";
import type { OrderResult } from "@/model";
import {
  curvePos,
  curveWeight,
  decimal,
  scaleLadder,
  sideLadder,
  splitSize,
  twapPlan,
  estLiq,
  insufficient,
  marginFor,
  needsReview,
  orderOutcome,
  parseSizePresets,
  riskSize,
  stepDecimals,
  tpslTrigger,
  validateTpsl,
  wireTpsl,
  floorToStep,
  fundsError,
  isOnStep,
  leverageError,
  priceError,
  sizeError,
} from "./trading";

test("isOnStep / floorToStep: whole steps with float slack", () => {
  expect(isOnStep(0.3, 0.1)).toBe(true);
  expect(isOnStep(97120.5, 0.5)).toBe(true);
  expect(isOnStep(97120.3, 0.5)).toBe(false);
  expect(isOnStep(123456.78, 0.01)).toBe(true);
  expect(floorToStep(1.239, 0.01)).toBe(1.23);
  expect(floorToStep(0.3, 0.1)).toBe(0.3);
});

test("sizeError: minimum, then lot multiple when the lot is known", () => {
  const ctx = { minOrder: 0.01, lot: 0.01, symbol: "SOL" };
  expect(sizeError(1.25, ctx)).toBeNull();
  expect(sizeError(0.005, ctx)).toBe("Minimum 0.01 SOL");
  expect(sizeError(1.5, { ...ctx, lot: 1, minOrder: 1 })).toBe("Size must be a multiple of 1");
  expect(sizeError(1.234567, { ...ctx, lot: undefined })).toBeNull();
});

test("priceError: positive and on tick", () => {
  expect(priceError(97120.5, 0.5)).toBeNull();
  expect(priceError(0, 0.5)).toBe("Price must be above 0");
  expect(priceError(97120.3, 0.5, "Limit price")).toBe("Limit price must be a multiple of 0.5");
});

test("fundsError: amount shape, decimals, minimum, available", () => {
  const usdc = { asset: "USDC", decimals: 6, min: 1, available: 50 };
  expect(fundsError("10.5", usdc)).toBeNull();
  expect(fundsError("", usdc)).toBe("Enter an amount");
  expect(fundsError("0", usdc)).toBe("Enter an amount");
  expect(fundsError("5.", usdc)).toBe("Enter an amount");
  expect(fundsError("1.1234567", usdc)).toBe("USDC allows 6 decimals");
  expect(fundsError("0.5", usdc)).toBe("Minimum 1 USDC");
  expect(fundsError("51", usdc)).toBe("Exceeds available");
  expect(fundsError("51", { ...usdc, available: undefined })).toBeNull();
});

test("leverageError: 1x to market max", () => {
  expect(leverageError(5, 10)).toBeNull();
  expect(leverageError(5, undefined)).toBeNull();
  expect(leverageError(20, 10)).toBe("Max leverage on this market is 10x");
  expect(leverageError(0, 10)).toBe("Leverage must be at least 1x");
});

test("tpslTrigger: % from entry by side", () => {
  expect(tpslTrigger(100, 5, "long", "tp")).toBeCloseTo(105);
  expect(tpslTrigger(100, 5, "long", "sl")).toBeCloseTo(95);
  expect(tpslTrigger(100, 5, "short", "tp")).toBeCloseTo(95);
  expect(tpslTrigger(100, 5, "short", "sl")).toBeCloseTo(105);
});

test("validateTpsl: direction and positivity", () => {
  expect(validateTpsl({ entry: 100, side: "long", takeProfit: { trigger: 110 }, stopLoss: { trigger: 90 } })).toEqual({});
  expect(validateTpsl({ entry: 100, side: "short", takeProfit: { trigger: 90 }, stopLoss: { trigger: 110 } })).toEqual({});
  expect(validateTpsl({ entry: 100, side: "long", takeProfit: { trigger: 95 }, stopLoss: { trigger: 100 } })).toEqual({
    takeProfit: "Take profit must be above entry",
    stopLoss: "Stop loss must be below entry",
  });
  expect(validateTpsl({ entry: 100, side: "short", takeProfit: { trigger: 105 } })).toEqual({ takeProfit: "Take profit must be below entry" });
  expect(validateTpsl({ entry: 100, side: "long", stopLoss: { trigger: 0 } }).stopLoss).toBe("Stop loss must be a positive price");
  expect(validateTpsl({ entry: 100, side: "long", stopLoss: { trigger: Number.NaN } }).stopLoss).toBe("Stop loss must be a positive price");
  expect(validateTpsl({ entry: 100, side: "long", takeProfit: { trigger: 110, limit: -1 } }).takeProfit).toBe("Take profit limit must be a positive price");
  expect(validateTpsl({ entry: 0, side: "long", takeProfit: { trigger: 50 } })).toEqual({});
  expect(validateTpsl({ entry: 100, side: "long" })).toEqual({});
});

test("wireTpsl: tick decimals, market when no limit", () => {
  expect(wireTpsl(undefined, 2)).toBeNull();
  expect(wireTpsl({ trigger: 105.12345 }, 2)).toEqual({ triggerPrice: "105.12", limitPrice: null });
  expect(wireTpsl({ trigger: 95, limit: 94.999 }, 2)).toEqual({ triggerPrice: "95", limitPrice: "95" });
});

test("riskSize: risk / stop distance, floored to lot", () => {
  expect(riskSize({ entry: 100, stop: 95, riskUsd: 50, lot: 0.01 })).toBe(10);
  expect(riskSize({ entry: 100, stop: 103, riskUsd: 10, lot: 0.01 })).toBe(3.33);
  expect(riskSize({ entry: 100, stop: 90, riskUsd: 3, lot: 0.1 })).toBe(0.3);
  expect(riskSize({ entry: 100, stop: 100, riskUsd: 50, lot: 0.01 })).toBeNull();
  expect(riskSize({ entry: 100, stop: 50, riskUsd: 0.1, lot: 0.01 })).toBeNull();
  expect(riskSize({ entry: 100, stop: 95, riskUsd: 0, lot: 0.01 })).toBeNull();
});

test("parseSizePresets", () => {
  expect(parseSizePresets("100, 500,1000")).toEqual([100, 500, 1000]);
  expect(parseSizePresets("0.5, 0.5 , 1,")).toEqual([0.5, 1]);
  expect(parseSizePresets("")).toBeNull();
  expect(parseSizePresets("1,2,3,4,5")).toBeNull();
  expect(parseSizePresets("100, abc")).toBeNull();
  expect(parseSizePresets("-5")).toBeNull();
});

test("needsReview: confirm-all and fat-finger guard", () => {
  const on = { confirmOrders: false, largeOrderPct: 25 };
  const perp = (notional: number, reduceOnly = false) => ({ kind: "perp" as const, notional, leverage: 5, reduceOnly });
  // margin 100 of 1000 = 10%
  expect(needsReview(perp(500), 1000, on)).toEqual({ review: false });
  // margin 620 of 1000 = 62%
  expect(needsReview(perp(3100), 1000, on)).toEqual({ review: true, pct: 62 });
  expect(needsReview(perp(3100, true), 1000, on)).toEqual({ review: false });
  expect(needsReview(perp(3100, true), 1000, { ...on, confirmOrders: true })).toEqual({ review: false });
  expect(needsReview(perp(5000), 1000, { ...on, largeOrderPct: 100 })).toEqual({ review: false });
  expect(needsReview(perp(500), 1000, { ...on, confirmOrders: true })).toEqual({ review: true });
  expect(needsReview({ kind: "prediction", amountUsd: 300 }, 1000, on)).toEqual({ review: true, pct: 30 });
  expect(needsReview({ kind: "prediction", amountUsd: 200 }, 1000, on)).toEqual({ review: false });
  expect(needsReview(perp(3100), undefined, on)).toEqual({ review: false });
  expect(needsReview(perp(3100), 0, on)).toEqual({ review: false });
});

test("order outcome mapping", () => {
  const r = (status: OrderResult["status"], extra: Partial<OrderResult> = {}): OrderResult => ({
    clientId: "c", venueOrderId: null, status, filledSize: 0, avgPrice: null, txSignature: null, message: null, ...extra,
  });
  expect(orderOutcome(r("filled"), "Close SOL", 1, "150")).toEqual({ level: "success", text: "Filled Close SOL @ 150" });
  expect(orderOutcome(r("partially_filled", { filledSize: 0.12345 }), "x", 1, "1").text).toStartWith("Filled 0.1235 / 1 · x");
  expect(orderOutcome(r("pending"), "x", 1, "1").level).toBe("info");
  expect(orderOutcome(r("open"), "x", 1, "1").level).toBe("info");
  expect(orderOutcome(r("rejected", { message: "no margin" }), "x", 1, "1")).toEqual({ level: "error", text: "Order rejected: no margin" });
  expect(orderOutcome(r("cancelled"), "x", 1, "1").text).toBe("Order cancelled: x");
});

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

const LINEAR = { shape: "linear", skew: 0.5 } as const;

test("splitSize: floors to lot, remainder on the last, sum exact", () => {
  expect(splitSize(1, [1, 1, 1], 0.01)).toEqual([0.33, 0.33, 0.34]);
  expect(splitSize(0.3, [1, 1], 0.1)).toEqual([0.1, 0.2]);
  expect(splitSize(1.005, [1, 1], 0.01)).toEqual([0.5, 0.5]);
  expect(splitSize(1, [], 0.01)).toEqual([]);
});

test("curves: linear even, skew bunches", () => {
  expect(curvePos(LINEAR, 0.25)).toBe(0.25);
  expect(curveWeight(LINEAR, 0.9)).toBe(1);
  expect(curvePos({ shape: "cubic", skew: 0 }, 0.5)).toBeCloseTo(0.125);
  expect(curvePos({ shape: "cubic", skew: 1 }, 0.5)).toBeCloseTo(0.875);
  expect(curveWeight({ shape: "cubic", skew: 1 }, 1)).toBeGreaterThan(curveWeight({ shape: "cubic", skew: 1 }, 0));
  expect(curvePos({ shape: "exponential", skew: 0 }, 0.5)).toBeLessThan(curvePos({ shape: "cubic", skew: 0 }, 0.5));
});

test("scaleLadder: linear buy from low to high, mirrored for sells", () => {
  const p = { priceA: 110, priceB: 100, orders: 3, size: 3, priceCurve: LINEAR, sizeCurve: LINEAR, tick: 0.01, lot: 0.01 };
  expect(scaleLadder({ ...p, side: "buy" })).toEqual([
    { price: 100, size: 1 },
    { price: 105, size: 1 },
    { price: 110, size: 1 },
  ]);
  expect(scaleLadder({ ...p, side: "sell" }).map((r) => r.price)).toEqual([110, 105, 100]);
  const bunched = scaleLadder({ ...p, side: "buy", orders: 5, priceCurve: { shape: "cubic", skew: 1 } }).map((r) => r.price);
  expect(bunched[3] - bunched[2]).toBeLessThan(bunched[1] - bunched[0]);
  const sized = scaleLadder({ ...p, side: "buy", sizeCurve: { shape: "cubic", skew: 1 } });
  expect(sized[2].size).toBeGreaterThan(sized[0].size);
  expect(sized.reduce((a, r) => a + r.size, 0)).toBeCloseTo(3);
});

test("sideLadder: below the quote for buys, above for sells, rounded away", () => {
  const p = { quote: 100, orders: 2, offsetBps: 25, rangeBps: 75, size: 1, priceCurve: LINEAR, sizeCurve: LINEAR, tick: 0.01, lot: 0.01 };
  expect(sideLadder({ ...p, side: "buy" })).toEqual([
    { price: 99.75, size: 0.5 },
    { price: 99, size: 0.5 },
  ]);
  expect(sideLadder({ ...p, side: "sell" }).map((r) => r.price)).toEqual([100.25, 101]);
  expect(sideLadder({ ...p, side: "buy", quote: 100.003, tick: 0.01 })[0].price).toBe(99.75);
});

test("twapPlan: slice floored to lot, interval = time / slices", () => {
  expect(twapPlan(1, 3, 600, 0.01)).toEqual({ slice: 0.33, intervalSecs: 200 });
});

test("unknown balance is not zero", () => {
  expect(insufficient(10, undefined)).toBe(false);
  expect(insufficient(10, 0)).toBe(true);
  expect(insufficient(10, 10)).toBe(false);
});
