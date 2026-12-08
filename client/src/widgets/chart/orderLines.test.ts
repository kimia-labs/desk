import { expect, test } from "bun:test";
import type { Desk, OpenOrder, Position, VenueAccount } from "@/model";
import { orderLines, pruneMoved, reducesPosition, snapToTick, type LineScope } from "./orderLines";

const SOL = { symbol: "SOL", venue: "phoenix" as const, tick: 0.01, decimals: 2, lot: 0.1 };
const scope: LineScope = { market: SOL, merged: false };

const position = (extra: Partial<Position> = {}): Position => ({
  venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 8, entry: 199.9, mark: 201, uPnl: 8.8, margin: 160, equityUsd: 168.8, ...extra,
});
const order = (extra: Partial<OpenOrder> = {}): OpenOrder => ({
  venue: "phoenix", symbol: "SOL", side: "buy", price: 195, size: 2, status: "open", orderType: "limit", venueOrderId: "o1", ...extra,
});
const account = (venue: VenueAccount["venue"], positions: Position[], openOrders: OpenOrder[]): VenueAccount => ({
  venue, status: "ok", equityUsd: 0, uPnl: 0, positions, openOrders,
});
const desk = (...venues: VenueAccount[]): Desk => ({ totalEquityUsd: 0, uPnl: 0, venues });

const summary = (lines: ReturnType<typeof orderLines>) => lines.map((l) => [l.label, l.price, l.draggable]);

test("position with liq, TP/SL legs and a resting limit", () => {
  const tp = order({ side: "sell", price: undefined, orderType: "take_profit_market", triggerPrice: 220, venueOrderId: "tp" });
  const sl = order({ side: "sell", price: 180, orderType: "stop_limit", triggerPrice: 181, venueOrderId: "sl" });
  const p = position({ liqPx: 150.5, takeProfit: 220, stopLoss: 181 });
  const lines = orderLines(desk(account("phoenix", [p], [tp, sl, order()])), scope);
  expect(summary(lines)).toEqual([
    ["Entry 8 @ 199.90", 199.9, false],
    ["Liq 150.50", 150.5, false],
    ["TP 220.00", 220, true],
    ["SL 181.00", 181, true],
    ["Buy 2 @ 195.00", 195, true],
  ]);
  expect(lines[2].action).toMatchObject({ kind: "tpsl", leg: "takeProfit", trigger: tp });
  expect(lines[3].action).toMatchObject({ kind: "tpsl", leg: "stopLoss", trigger: sl });
});

test("TP/SL fall back to the trigger row when the position has no price", () => {
  const sl = order({ side: "sell", price: undefined, orderType: "stop_market", triggerPrice: 185, venueOrderId: "sl" });
  const lines = orderLines(desk(account("phoenix", [position()], [sl])), scope);
  expect(summary(lines)).toEqual([["Entry 8 @ 199.90", 199.9, false], ["SL 185.00", 185, true]]);
});

test("other markets, other venues, predictions and non-resting orders are skipped", () => {
  const lines = orderLines(
    desk(
      account("phoenix", [position({ symbol: "BTC" }), position({ kind: "prediction" })], [order({ status: "pending" }), order({ orderType: "market" })]),
      account("pacifica", [position({ venue: "pacifica" })], [order({ venue: "pacifica" })]),
    ),
    scope,
  );
  expect(lines).toEqual([]);
});

test("merged chart takes every venue and names it", () => {
  const lines = orderLines(desk(account("phoenix", [], [order()]), account("pacifica", [], [order({ venue: "pacifica", venueOrderId: "o2" })])), {
    ...scope,
    merged: true,
  });
  expect(lines.map((l) => [l.id, l.label])).toEqual([
    ["order:phoenix:o1", "Buy 2 @ 195.00 · Phoenix"],
    ["order:pacifica:o2", "Buy 2 @ 195.00 · Pacifica"],
  ]);
});

test("a dragged line shows its new price until the desk moves", () => {
  const moved = { "order:phoenix:o1": { from: 195, to: 194.5 } };
  expect(summary(orderLines(desk(account("phoenix", [], [order()])), scope, moved))).toEqual([["Buy 2 @ 194.50", 194.5, true]]);
  expect(summary(orderLines(desk(account("phoenix", [], [order({ price: 193 })])), scope, moved))).toEqual([["Buy 2 @ 193.00", 193, true]]);
});

test("pruneMoved keeps moves the desk hasn't caught up with", () => {
  const lines = orderLines(desk(account("phoenix", [], [order()])), scope);
  const pending = { "order:phoenix:o1": { from: 195, to: 194.5 } };
  expect(pruneMoved(pending, lines)).toBe(pending);
  expect(pruneMoved({ ...pending, "order:phoenix:gone": { from: 1, to: 2 } }, lines)).toEqual(pending);
  expect(pruneMoved({ "order:phoenix:o1": { from: 196, to: 194.5 } }, lines)).toEqual({});
});

test("no desk → no lines", () => {
  expect(orderLines(null, scope)).toEqual([]);
});

test("snapToTick rounds to the tick without float noise", () => {
  expect(snapToTick(194.5049, SOL)).toBe(194.5);
  expect(snapToTick(0.1 + 0.2, { tick: 0.1, decimals: 1 })).toBe(0.3);
  expect(snapToTick(201.37, { tick: 0.5, decimals: 1 })).toBe(201.5);
});

test("reducesPosition: closing-side limit on an open position only", () => {
  const long = desk(account("phoenix", [position()], []));
  expect(reducesPosition(order({ side: "sell" }), long)).toBe(true);
  expect(reducesPosition(order({ side: "buy" }), long)).toBe(false);
  expect(reducesPosition(order({ side: "sell", symbol: "BTC" }), long)).toBe(false);
  expect(reducesPosition(order({ side: "buy" }), desk(account("phoenix", [position({ side: "short" })], [])))).toBe(true);
  expect(reducesPosition(order({ side: "sell" }), null)).toBe(false);
});
