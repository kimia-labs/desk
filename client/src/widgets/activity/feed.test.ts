import { expect, test } from "bun:test";
import type { Desk, Fill, OpenOrder, VenueAccount } from "@/model";
import { MAX_ROWS, buildFeed, closedOrderEvents, fillEvents, placedEvents } from "./feed";

const order = (id: string, extra: Partial<OpenOrder> = {}): OpenOrder => ({
  venue: "pacifica", symbol: "SOL", side: "buy", size: 1, price: 100, status: "open", orderType: "limit", venueOrderId: id, reduceOnly: false, ...extra,
});
const fill = (id: string, at: number): Fill => ({ id, venue: "pacifica", symbol: "SOL", side: "sell", price: 101, size: 1, feeUsd: 0.05, at });
const account = (orders: OpenOrder[], status: VenueAccount["status"] = "ok"): VenueAccount => ({
  venue: "pacifica", status, equityUsd: 0, uPnl: 0, positions: [], openOrders: orders,
});
const desk = (...venues: VenueAccount[]): Desk => ({ totalEquityUsd: 0, uPnl: 0, venues });

test("placedEvents keeps only orders with a creation time", () => {
  const events = placedEvents([order("a", { createdAt: 5 }), order("b")]);
  expect(events.map((e) => [e.kind, e.at, e.id])).toEqual([["placed", 5, "placed:pacifica:a"]]);
});

test("closedOrderEvents reports orders that left a live venue", () => {
  const prev = desk(account([order("a"), order("b")]));
  expect(closedOrderEvents(prev, desk(account([order("b")])), 9).map((e) => e.id)).toEqual(["closed:pacifica:a"]);
  expect(closedOrderEvents(prev, desk(account([], "disconnected")), 9)).toEqual([]);
});

test("buildFeed filters by kind and venue, newest first, capped", () => {
  const events = [...fillEvents([fill("f1", 1), fill("f2", 3)]), ...placedEvents([order("a", { createdAt: 2 })])];
  expect(buildFeed(events, "all", "all").map((e) => e.at)).toEqual([3, 2, 1]);
  expect(buildFeed(events, "trades", "all").every((e) => e.kind === "trade")).toBe(true);
  expect(buildFeed(events, "orders", "all").map((e) => e.kind)).toEqual(["placed"]);
  expect(buildFeed(events, "all", "phoenix")).toEqual([]);
  const many = fillEvents(Array.from({ length: MAX_ROWS + 5 }, (_, i) => fill(`x${i}`, i)));
  expect(buildFeed(many, "all", "all")).toHaveLength(MAX_ROWS);
});
