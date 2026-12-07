import { expect, test } from "bun:test";
import type { OrderResult } from "@/model";
import { decimal, estLiq, insufficient, marginFor, orderOutcome, stepDecimals } from "./trading";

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

test("unknown balance is not zero", () => {
  expect(insufficient(10, undefined)).toBe(false);
  expect(insufficient(10, 0)).toBe(true);
  expect(insufficient(10, 10)).toBe(false);
});
