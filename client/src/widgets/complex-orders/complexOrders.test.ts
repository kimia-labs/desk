import { expect, test } from "bun:test";
import type { Market, Position } from "@/model";
import type { TicketLeverage } from "@/widgets/order-ticket/leverage";
import type { BracketDraft } from "./complexOrders";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { EMPTY_BRACKET, bracketError, bracketLabel, bracketPriceNote, bracketQuote, buildBracket, carryBracket, describeBracket, exitErrors, exitLegs, exitNote } = await import("./complexOrders");
const { ticketLeverage } = await import("@/widgets/order-ticket/leverage");

const sol = { id: "pacifica:SOL", venue: "pacifica", kind: "perp", symbol: "SOL", tick: 0.01, lot: 0.01, decimals: 2 } as Market;
const ctx = { market: sol, marketPrice: 100, availableUsd: 1000, leverage: { value: 5, toSend: undefined, isKnown: false } as TicketLeverage };
const draft = (extra: Partial<BracketDraft> = {}): BracketDraft => ({ ...EMPTY_BRACKET, size: "1", takeProfit: "110", stopLoss: "95", ...extra });

test("bracketError walks entry, size, both legs, sides, margin", () => {
  expect(bracketError(draft(), ctx)).toBeNull();
  expect(bracketError(draft({ entryType: "limit" }), ctx)).toBe("Enter a limit price");
  expect(bracketError(draft(), { ...ctx, marketPrice: 0 })).toBe("Waiting for a price");
  expect(bracketError(draft({ size: "" }), ctx)).toBe("Enter a size");
  expect(bracketError(draft({ size: "0.001" }), ctx)).toBe("Minimum 0.01 SOL ($1.00)");
  expect(bracketError(draft({ size: "1.005" }), ctx)).toBe("Size must be a multiple of 0.01");
  expect(bracketError(draft({ entryType: "limit", limitPrice: "100.005" }), ctx)).toBe("Limit price must be a multiple of 0.01");
  expect(bracketError(draft(), { ...ctx, leverage: { value: 20, toSend: 20, isKnown: true }, market: { ...ctx.market, maxLeverage: 10 } })).toBe("Max leverage on this market is 10x");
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
    leverage: undefined,
    takeProfit: { triggerPrice: "110", limitPrice: null },
    stopLoss: { triggerPrice: "95", limitPrice: null },
  });
  const limit = buildBracket(draft({ side: "short", entryType: "limit", limitPrice: "100.123", takeProfit: "90", stopLoss: "105" }), ctx, "id");
  expect(limit.side).toBe("sell");
  expect(limit.kind).toEqual({ type: "limit", price: "100.12", tif: "gtc" });
});

test("label and approval text have the size and prices that are sent", () => {
  const btc = { ...ctx, market: { ...sol, symbol: "BTC", lot: 0.00001, tick: 0.5, decimals: 1 }, marketPrice: 97_000 };
  const typed = draft({ size: "0.00012", entryType: "limit", limitPrice: "96900.5", takeProfit: "99000", stopLoss: "95000.5" });
  expect(buildBracket(typed, btc, "id").size.value).toBe("0.00012");
  expect(bracketLabel(typed, btc.market)).toBe("Bracket Long 0.00012 BTC");
  expect(describeBracket(typed, btc)).toBe("Bracket Long 0.00012 BTC @ 96900.5 on Pacifica · TP 99000, SL 95000.5");
  expect(describeBracket(draft({ side: "short", takeProfit: "", stopLoss: "" }), ctx)).toBe("Bracket Short 1 SOL on Pacifica");
});

test("the venue's dollar minimum is checked before sending", () => {
  expect(bracketError(draft({ size: "0.05" }), { ...ctx, market: { ...sol, minNotionalUsd: 10 } })).toBe("Minimum 0.1 SOL ($10.00)");
});

test("a limit far from the market needs a confirm, a market entry or a normal limit doesn't", () => {
  const limit = (limitPrice: string) => bracketPriceNote(draft({ entryType: "limit", limitPrice, takeProfit: "", stopLoss: "" }), ctx);
  expect(limit("1000")).toBe("Price is 900.0% above the market");
  expect(limit("10")).toBe("Price is 90.0% below the market");
  expect([limit("99"), bracketPriceNote(draft({ limitPrice: "1000" }), ctx)]).toEqual([null, null]);
});

test("another coin starts without the old size and prices; the same coin elsewhere keeps size and exits", () => {
  const typed = draft({ entryType: "limit", limitPrice: "100" });
  expect(carryBracket(sol, { ...sol, id: "pacifica:BTC", symbol: "BTC" }, typed)).toEqual({ ...typed, limitPrice: "", size: "", takeProfit: "", stopLoss: "" });
  expect(carryBracket(sol, { ...sol, id: "phoenix:SOL", venue: "phoenix" }, typed)).toEqual({ ...typed, limitPrice: "" });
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

test("a slipped or useless exit needs a confirm, in the bracket and on an open position", () => {
  expect(bracketPriceNote(draft({ stopLoss: "9.5" }), ctx)).toBe("Stop loss is 90.5% away from the entry");
  expect(bracketPriceNote(draft({ stopLoss: "80" }), ctx, 82)).toContain("past the liquidation price");
  expect(bracketPriceNote(draft(), ctx, 82)).toBeNull();
  expect(exitNote(position, { takeProfit: "110", stopLoss: "9" }, undefined)).toBe("Stop loss is 91.0% away from the mark");
  expect(exitNote(position, { takeProfit: "110", stopLoss: "80" }, 82)).toContain("past the liquidation price");
  // entered at 10, now 100: a stop at 90 is a normal one
  expect(exitNote({ ...position, entry: 10 }, { takeProfit: "110", stopLoss: "90" }, 5)).toBeNull();
});

test("the bracket leaves the account's leverage alone until the trader picks one", () => {
  const at = (leverage: TicketLeverage) => ({ ...ctx, leverage });
  // the venue has 12x: margin is worked out at 12x and nothing is set
  const venues = ticketLeverage(sol, 12, undefined, false);
  expect(buildBracket(draft(), at(venues), "id").leverage).toBeUndefined();
  expect(bracketQuote(draft({ size: "12" }), at(venues)).margin).toBe(100);
  expect(buildBracket(draft(), at(ticketLeverage(sol, 12, 3, false)), "id").leverage).toBe(3);
  expect(buildBracket(draft(), at(ticketLeverage({ ...sol, venue: "phoenix" }, undefined, 3, false)), "id").leverage).toBeUndefined();
});
