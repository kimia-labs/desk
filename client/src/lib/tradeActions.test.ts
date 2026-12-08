import { expect, test } from "bun:test";
import type { OpenOrder, Position } from "@/model";

// tradeActions pulls in the persisted stores, which read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { closeOrder, isCancellable, limitAtBestOrder, reverseOrders, tpslLegOf } = await import("./tradeActions");

const SOL = { lot: 0.01, tick: 0.001, decimals: 3 };
const position = (extra: Partial<Position> = {}): Position => ({
  venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1.37, entry: 150, mark: 151, uPnl: 1.37, margin: 30, equityUsd: 31.37, ...extra,
});

test("closeOrder floors the fraction to the lot, never up", () => {
  expect(closeOrder(position(), 1, SOL)?.size).toEqual({ unit: "base", value: "1.37" });
  // 0.685 → 0.68, 0.3425 → 0.34
  expect(closeOrder(position(), 0.5, SOL)?.size.value).toBe("0.68");
  expect(closeOrder(position(), 0.25, SOL)?.size.value).toBe("0.34");
  // float slack: 0.3 of 1 lot-0.1 position is exactly 3 lots
  expect(closeOrder(position({ size: 1 }), 0.3, { ...SOL, lot: 0.1 })?.size.value).toBe("0.3");
  expect(closeOrder(position({ size: 0.01 }), 0.5, SOL)).toBeNull();
  expect(() => closeOrder(position(), 0, SOL)).toThrow(RangeError);
  expect(() => closeOrder(position(), 1.5, SOL)).toThrow(RangeError);
});

test("closeOrder sides: reduce-only perps, sell held outcome for predictions", () => {
  expect(closeOrder(position(), 1, SOL)).toMatchObject({ side: "sell", reduceOnly: true, kind: { type: "market" } });
  expect(closeOrder(position({ side: "short" }), 1, SOL)).toMatchObject({ side: "buy", reduceOnly: true });
  const yes = position({ venue: "jupiter_predict", kind: "prediction", side: "yes", size: 12.3456789 });
  expect(closeOrder(yes, 1, undefined)).toMatchObject({ side: "sell", outcome: "yes", reduceOnly: false, size: { value: "12.345678" } });
});

test("limitAtBestOrder: reduce-only GTC at the tick", () => {
  expect(limitAtBestOrder(position(), 151.23456, SOL)).toMatchObject({
    side: "sell",
    reduceOnly: true,
    size: { value: "1.37" },
    kind: { type: "limit", price: "151.235", tif: "gtc" },
  });
  expect(limitAtBestOrder(position({ kind: "prediction", side: "yes" }), 0.5, SOL)).toBeNull();
});

test("reverseOrders: full close then same-size opposite open", () => {
  const [close, open] = reverseOrders(position({ side: "short" }), SOL)!;
  expect(close).toMatchObject({ side: "buy", reduceOnly: true, size: { value: "1.37" } });
  expect(open).toMatchObject({ side: "buy", reduceOnly: false, size: { value: "1.37" } });
  expect(open.clientId).not.toBe(close.clientId);
});

test("tpslLegOf / isCancellable: trigger legs and pending orders survive cancel-all", () => {
  const order = (extra: Partial<OpenOrder>): OpenOrder => ({
    venue: "phoenix", symbol: "SOL", side: "sell", size: 1, status: "open", orderType: "limit", venueOrderId: "1", ...extra,
  });
  expect(tpslLegOf(order({ orderType: "take_profit_market", triggerPrice: 160 }))).toBe("takeProfit");
  expect(tpslLegOf(order({ orderType: "stop_limit", triggerPrice: 140, price: 139 }))).toBe("stopLoss");
  expect(tpslLegOf(order({ orderType: "stop_market" }))).toBeNull();
  expect(tpslLegOf(order({}))).toBeNull();
  expect(isCancellable(order({}))).toBe(true);
  expect(isCancellable(order({ status: "pending" }))).toBe(false);
  expect(isCancellable(order({ orderType: "stop_market", triggerPrice: 140 }))).toBe(false);
});
