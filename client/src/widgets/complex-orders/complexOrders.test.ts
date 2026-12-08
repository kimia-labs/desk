import { expect, test } from "bun:test";
import type { Position } from "@/model";
import { EMPTY_BRACKET, bracketError, buildBracket, exitErrors, exitLegs, type BracketDraft } from "./complexOrders";

const ctx = { market: { symbol: "SOL", tick: 0.01, lot: 0.01, decimals: 2, minSize: undefined }, marketPrice: 100, availableUsd: 1000 };
const draft = (extra: Partial<BracketDraft> = {}): BracketDraft => ({ ...EMPTY_BRACKET, size: "1", takeProfit: "110", stopLoss: "95", ...extra });

test("bracketError walks entry, size, both legs, sides, margin", () => {
  expect(bracketError(draft(), ctx)).toBeNull();
  expect(bracketError(draft({ entryType: "limit" }), ctx)).toBe("Enter a limit price");
  expect(bracketError(draft(), { ...ctx, marketPrice: 0 })).toBe("Waiting for a price");
  expect(bracketError(draft({ size: "" }), ctx)).toBe("Enter a size");
  expect(bracketError(draft({ size: "0.001" }), ctx)).toBe("Minimum 0.01 SOL");
  expect(bracketError(draft({ size: "1.005" }), ctx)).toBe("Size must be a multiple of 0.01");
  expect(bracketError(draft({ entryType: "limit", limitPrice: "100.005" }), ctx)).toBe("Limit price must be a multiple of 0.01");
  expect(bracketError(draft({ leverage: 20 }), { ...ctx, market: { ...ctx.market, maxLeverage: 10 } })).toBe("Max leverage on this market is 10x");
  expect(bracketError(draft({ takeProfit: "" }), ctx)).toBe("Enter a take profit");
  expect(bracketError(draft({ stopLoss: "" }), ctx)).toBe("Enter a stop loss");
  expect(bracketError(draft({ takeProfit: "90" }), ctx)).toBe("Take profit must be above entry");
  expect(bracketError(draft({ side: "short" }), ctx)).toBe("Take profit must be below entry");
  // 100 SOL × $100 / 5x = $2000 margin > $1000
  expect(bracketError(draft({ size: "100" }), ctx)).toBe("Insufficient margin");
});

test("buildBracket sends one order with both legs attached", () => {
  const market = buildBracket(draft(), ctx, "id");
  expect(market).toMatchObject({
    clientId: "id",
    symbol: "SOL",
    side: "buy",
    kind: { type: "market" },
    size: { unit: "base", value: "1" },
    reduceOnly: false,
    leverage: 5,
    takeProfit: { triggerPrice: "110", limitPrice: null },
    stopLoss: { triggerPrice: "95", limitPrice: null },
  });
  const limit = buildBracket(draft({ side: "short", entryType: "limit", limitPrice: "100.123", takeProfit: "90", stopLoss: "105" }), ctx, "id");
  expect(limit.side).toBe("sell");
  expect(limit.kind).toEqual({ type: "limit", price: "100.12", tif: "gtc" });
});

const position: Position = { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 20, equityUsd: 20 };

test("exitErrors requires both legs on the right side of mark", () => {
  expect(exitErrors(position, { takeProfit: "110", stopLoss: "90" })).toEqual({});
  expect(exitErrors(position, { takeProfit: "", stopLoss: "110" })).toEqual({ takeProfit: "Required", stopLoss: "Must be below mark" });
  expect(exitLegs({ takeProfit: "110.004", stopLoss: "90" }, 2)).toEqual({
    takeProfit: { triggerPrice: "110", limitPrice: null },
    stopLoss: { triggerPrice: "90", limitPrice: null },
  });
});
