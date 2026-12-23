import { describe, expect, test } from "bun:test";
import type { Market, OrderResult, Position, VenueAccount } from "@/model";
import {
  availableFor,
  curvePos,
  curveWeight,
  decimal,
  scaleLadder,
  sideLadder,
  splitSize,
  twapPlan,
  estLiq,
  exitWarning,
  heldLeverage,
  maintMarginOf,
  minOrderSize,
  minOrderText,
  priceWarning,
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
  expect(orderOutcome({ ...r("filled"), latencyMs: 1412.4 }, "x", 1, "1").text).toBe("Filled x @ 1 · 1,412 ms");
  expect(orderOutcome(r("filled"), "x", 1, "1").text).toBe("Filled x @ 1");
  expect(orderOutcome(r("partially_filled", { filledSize: 0.12345 }), "x", 1, "1").text).toStartWith("Filled 0.12345 / 1 · x");
  expect(orderOutcome(r("filled", { message: "The position has NO stop-loss" }), "x", 1, "1")).toEqual({ level: "error", text: "Filled x @ 1. The position has NO stop-loss" });
  expect(orderOutcome(r("partially_filled", { filledSize: 1, message: "The position has NO stop-loss" }), "x", 2, "1").level).toBe("error");
  expect(orderOutcome(r("pending"), "x", 1, "1").level).toBe("info");
  expect(orderOutcome(r("open"), "x", 1, "1").level).toBe("info");
  expect(orderOutcome(r("rejected", { message: "no margin" }), "x", 1, "1")).toEqual({ level: "error", text: "Order rejected: no margin" });
  expect(orderOutcome(r("cancelled"), "x", 1, "1").text).toBe("Order cancelled: x");
});

describe("estLiq: isolated margin and separate accounts", () => {
  const perp = (symbol: string, side: "long" | "short", size: number, mark: number, more: Partial<Position> = {}) =>
    ({ venue: "hyperliquid", kind: "perp", symbol, side, size, entry: mark, mark, uPnl: 0, margin: 0, equityUsd: 0, ...more }) as Position;
  const account = (equityUsd: number, positions: Position[] = [], more: Partial<VenueAccount> = {}): VenueAccount => ({ venue: "hyperliquid", status: "ok", equityUsd, uPnl: 0, positions, openOrders: [], ...more });
  const maintOf = (s: string) => ({ SOL: 0.025, ETH: 0.01, "xyz:TSLA": 0.05 })[s];
  const liq = (a: VenueAccount, p: Partial<Parameters<typeof estLiq>[0]> = {}) => estLiq({ account: a, maintOf, symbol: "SOL", side: "long", size: 50, price: 100, ...p });

  test("a held isolated position matches the venue's own example, whatever else the account has", () => {
    // Hyperliquid docs, clearinghouseState: 0.0335 ETH, 20x isolated, liquidationPx 2866.26936529
    const eth = perp("ETH", "long", 0.0335, 100.02765 / 0.0335, { marginMode: "isolated", equityUsd: 4.967826 });
    expect(liq(account(13_109, [eth]), { symbol: "ETH", size: 0, price: eth.mark })).toBeCloseTo(2866.26936529, 3);
  });

  test("a new isolated order stands on its own margin, not the account's", () => {
    // $5,000 at 10x puts up $500: 500 + 50(x - 100) = 1.25x → 4500 / 48.75
    expect(liq(account(100_000), { mode: "isolated", leverage: 10 })).toBeCloseTo(4500 / 48.75, 4);
    // cross would call the same order safe at any price
    expect(liq(account(100_000), { mode: "cross", leverage: 10 })).toBeNull();
    // the leverage isn't known: no guess
    expect(liq(account(100_000), { mode: "isolated" })).toBeUndefined();
  });

  test("adding to an isolated position adds its margin; going against it gives no number", () => {
    const sol = perp("SOL", "long", 50, 100, { marginMode: "isolated", equityUsd: 500 });
    // 1000 + 100(x - 100) = 2.5x → 9000 / 97.5
    expect(liq(account(5_000, [sol]), { leverage: 10 })).toBeCloseTo(9000 / 97.5, 4);
    expect(liq(account(5_000, [sol]), { side: "short", leverage: 10 })).toBeUndefined();
  });

  test("cross positions can't use the margin of isolated ones, or a builder exchange's money", () => {
    const eth = perp("ETH", "long", 1, 3000, { marginMode: "isolated", equityUsd: 400 });
    const pools = [{ group: "xyz", equityUsd: 600, availableUsd: 600 }];
    // 2000 - 400 - 600 = 1000 back the order: 4000 / 48.75
    expect(liq(account(2_000, [eth], { pools }))).toBeCloseTo(4000 / 48.75, 4);
    // and a builder market only has its own: 600 + 10(x - 100) = 0.5x → 400 / 9.5
    expect(liq(account(2_000, [eth], { pools }), { symbol: "xyz:TSLA", size: 10 })).toBeCloseTo(400 / 9.5, 4);
    expect(liq(account(2_000), { symbol: "xyz:TSLA", size: 10 })).toBeUndefined();
    // one balance for everything: how much is left can't be told
    expect(liq(account(2_000, [eth], { balances: [{ token: "USDC", total: 2_000, held: 0, usd: 2_000 }] }))).toBeUndefined();
  });
});

test("availableFor: a builder exchange only has its own money", () => {
  const a: VenueAccount = { venue: "hyperliquid", status: "ok", equityUsd: 900, availableUsd: 500, uPnl: 0, positions: [], openOrders: [], pools: [{ group: "xyz", equityUsd: 40, availableUsd: 30 }] };
  expect(availableFor(a, "SOL")).toBe(500);
  expect(availableFor(a, "xyz:TSLA")).toBe(30);
  expect(availableFor(a, "flx:GOLD")).toBe(0);
  expect(availableFor(undefined, "SOL")).toBeUndefined();
  // one balance for everything
  expect(availableFor({ ...a, pools: undefined, balances: [{ token: "USDC", total: 900, held: 0, usd: 900 }] }, "flx:GOLD")).toBe(500);
});

describe("estLiq: cross margin", () => {
  const perp = (symbol: string, side: "long" | "short", size: number, mark: number, liqPx?: number) => ({ venue: "pacifica", kind: "perp", symbol, side, size, entry: mark, mark, uPnl: 0, margin: 0, equityUsd: 0, liqPx }) as Position;
  const account = (equityUsd: number, positions: Position[] = [], status: VenueAccount["status"] = "ok"): VenueAccount => ({ venue: "pacifica", status, equityUsd, uPnl: 0, positions, openOrders: [] });
  // SOL maintenance 2.5% (20x max), BTC 1% (50x max)
  const maintOf = (s: string) => ({ SOL: 0.025, BTC: 0.01 })[s];
  const liq = (a: VenueAccount | undefined, side: "long" | "short", size: number, price: number, feeUsd = 0) => estLiq({ account: a, maintOf, symbol: "SOL", side, size, price, feeUsd });

  test("a new position uses the whole account's equity, not the ticket's leverage", () => {
    // $1,000, long 50 SOL @ 100: 1000 + 50(x - 100) = 0.025 * 50x → x = 4000 / 48.75
    expect(liq(account(1000), "long", 50, 100)).toBeCloseTo(82.0513, 4);
    // short: 1000 - 50(x - 100) = 1.25x → x = 6000 / 51.25
    expect(liq(account(1000), "short", 50, 100)).toBeCloseTo(117.0732, 4);
    // a $10 fee leaves $990
    expect(liq(account(1000), "long", 50, 100, 10)).toBeCloseTo(4010 / 48.75, 4);
    // equity covers the whole position: no price liquidates it
    expect(liq(account(5000), "long", 50, 100)).toBeNull();
  });

  test("what is already held counts: adding, reducing past flat, other coins", () => {
    // holds 30 long at mark 110, adds 20 @ 111: 1000 + 30(x - 110) + 20(x - 111) = 1.25x → 4520 / 48.75
    expect(liq(account(1000, [perp("SOL", "long", 30, 110)]), "long", 20, 111)).toBeCloseTo(4520 / 48.75, 4);
    // sells 50 against 30 long: 20 short is left. 1000 + 30(x - 100) - 50(x - 100) = 0.5x → 3000 / 20.5
    expect(liq(account(1000, [perp("SOL", "long", 30, 100)]), "short", 50, 100)).toBeCloseTo(3000 / 20.5, 4);
    // exactly flat: nothing left to liquidate
    expect(liq(account(1000, [perp("SOL", "long", 50, 100)]), "short", 50, 100)).toBeUndefined();
    // 0.1 BTC @ 50,000 needs 1% = $50 of the equity
    expect(liq(account(1000, [perp("BTC", "long", 0.1, 50_000)]), "long", 50, 100)).toBeCloseTo(4050 / 48.75, 4);
  });

  test("no number when it can't be trusted", () => {
    expect(liq(undefined, "long", 50, 100)).toBeUndefined();
    expect(liq(account(1000, [], "stale"), "long", 50, 100)).toBeUndefined();
    expect(liq(account(0), "long", 50, 100)).toBeUndefined();
    expect(liq(account(1000, [perp("WIF", "long", 1, 2)]), "long", 50, 100)).toBeUndefined();
    expect(liq(account(1000, [perp("BTC", "long", 0.1, 0)]), "long", 50, 100)).toBeUndefined();
    // the venue puts the held 50 SOL at 82.05; ours agrees. If it says 95 it knows something we don't
    expect(liq(account(1000, [perp("SOL", "long", 50, 100, 82.05)]), "long", 1, 100)).toBeGreaterThan(82);
    expect(liq(account(1000, [perp("SOL", "long", 50, 100, 95)]), "long", 1, 100)).toBeUndefined();
  });

  test("maintenance falls back to half the initial margin at max leverage", () => {
    expect(maintMarginOf({ maxLeverage: 20 } as Market)).toBe(0.025);
    expect(maintMarginOf({ maxLeverage: 20, costs: { takerFee: 0, makerFee: 0, maintMargin: 0.03 } } as Market)).toBe(0.03);
    expect(maintMarginOf({} as Market)).toBeUndefined();
  });
});

test("margin: from the ticket's leverage, or the one the account holds the market at", () => {
  expect(marginFor(300, 5)).toBe(60);
  expect(heldLeverage({ size: 10, mark: 100, margin: 100 } as Position)).toBe(10);
  expect(heldLeverage({ size: 10, mark: 100, margin: 0 } as Position)).toBe(1);
  expect(heldLeverage(undefined)).toBe(1);
  // nothing held: the venue's own setting, when it could be read
  expect(heldLeverage(undefined, 20)).toBe(20);
  expect(heldLeverage(undefined, null)).toBe(1);
  expect(heldLeverage({ size: 10, mark: 100, margin: 100 } as Position, 20)).toBe(10);
});

test("priceWarning: a slip of the finger, not a normal limit", () => {
  const at = (side: "buy" | "sell", price: number) => priceWarning({ side, price, market: 150 });
  expect(at("buy", 1500)).toBe("Price is 900.0% above the market");
  expect(at("sell", 15)).toBe("Price is 90.0% below the market");
  expect(at("buy", 15)).toBe("Price is 90.0% below the market");
  expect(at("sell", 1500)).toBe("Price is 900.0% above the market");
  for (const [side, price] of [["buy", 150], ["buy", 151], ["buy", 140], ["buy", 125], ["sell", 149], ["sell", 170]] as const) expect(at(side, price)).toBeNull();
  expect(at("buy", 153)).toBe("Price is 2.0% above the market");
  expect(priceWarning({ side: "buy", price: 1, market: 0 })).toBe("No live price to check the price against");
});

test("minOrderSize: lot, venue minimum, and the dollar minimum rounded up to a lot", () => {
  expect(minOrderSize({ lot: 0.01 }, 196)).toBe(0.01);
  expect(minOrderSize({ lot: 0.01, minSize: 0.05 }, 196)).toBe(0.05);
  expect(minOrderSize({ lot: 0.01, minNotionalUsd: 10 }, 196)).toBe(0.06);
  expect(minOrderSize({ lot: 0.01, minNotionalUsd: 10 }, 100)).toBe(0.1);
  expect(minOrderSize({ lot: 0.01, minNotionalUsd: 10 }, 0)).toBe(0.01);
  expect(minOrderText(0.06, "SOL", 196)).toBe("Minimum 0.06 SOL ($11.76)");
  expect(minOrderText(0.00001, "BTC", 0)).toBe("Minimum 0.00001 BTC");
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

test("exitWarning: a slipped digit asks, a wide stop doesn't", () => {
  const long = (stop: number, target = 110, limit?: number) => exitWarning({ side: "long", price: 100, liqs: [], takeProfit: { trigger: target }, stopLoss: { trigger: stop, limit } });
  expect(long(95)).toBeNull();
  expect(long(40)).toBeNull();
  expect(long(95, 250)).toBeNull();
  expect(long(9.5)).toBe("Stop loss is 90.5% away from the entry");
  expect(long(95, 1100)).toBe("Take profit is 1,000.0% away from the entry");
  expect(long(9.5, 1100)).toBe("Take profit is 1,000.0% away from the entry. Stop loss is 90.5% away from the entry");
  // a stop limit that can't fill leaves the position open
  expect(long(95, 110, 950)).toBe("Stop loss limit is far from its trigger");
  expect(exitWarning({ side: "short", price: 100, than: "mark", liqs: [], stopLoss: { trigger: 1050 } })).toBe("Stop loss is 950.0% away from the mark");
});

test("exitWarning: a stop past the liquidation price never gets its turn", () => {
  const past = "Stop loss is past the liquidation price, so the position would be liquidated first";
  const stop = (side: "long" | "short", trigger: number, ...liqs: (number | null | undefined)[]) => exitWarning({ side, price: 100, liqs, stopLoss: { trigger } });
  expect([stop("long", 80, 82), stop("long", 82, 82), stop("short", 120, 117)]).toEqual([past, past, past]);
  expect([stop("long", 85, 82), stop("short", 115, 117), stop("long", 80, null), stop("long", 80, undefined)]).toEqual([null, null, null, null]);
  // a split: one venue is enough
  expect(stop("long", 80, 60, 82)).toBe(past);
  // a short that only trims a long: what is left is liquidated below, the stop above isn't past that
  expect(stop("short", 110, 60)).toBeNull();
});
