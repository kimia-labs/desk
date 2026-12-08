import { expect, test } from "bun:test";
import type { Market, OpenOrder, Position } from "@/model";
import { describeOrder, lotSize, ownOrders, perpPosition, signedSize, toRequest } from "./actions";

const market: Market = { id: "phoenix:SOL", venue: "phoenix", kind: "perp", symbol: "SOL", name: "SOL-PERP", decimals: 2, tick: 0.01, lot: 0.1, isolatedOnly: false };

const order = (p: Partial<OpenOrder>): OpenOrder => ({
  venue: "phoenix",
  symbol: "SOL",
  side: "buy",
  price: 100,
  size: 1,
  status: "open",
  orderType: "limit",
  venueOrderId: "x",
  ...p,
});

test("lotSize floors lots × multiplier to the lot", () => {
  expect(lotSize(3, 0.1, market)).toBe(0.3);
  expect(lotSize(1, 0.25, market)).toBe(0.2);
  expect(lotSize(0, 1, market)).toBe(0);
  expect(lotSize(2, 1.5, { lot: undefined })).toBe(3);
});

test("limit click → GTC or post-only at the tick; market carries slippage; reduce flag passes through", () => {
  const limit = toRequest({ side: "buy", size: 0.3, price: 150.123, post: true, reduce: false }, market);
  expect(limit).toMatchObject({ side: "buy", kind: { type: "limit", price: "150.12", tif: "post_only" }, size: { unit: "base", value: "0.3" }, reduceOnly: false });
  const mkt = toRequest({ side: "sell", size: 1, post: true, reduce: true }, market);
  expect(mkt.kind.type).toBe("market");
  expect(mkt.reduceOnly).toBe(true);
  expect(describeOrder({ side: "sell", size: 1, price: 150, post: true, reduce: true }, market)).toBe("Limit sell 1 SOL @ 150 · post · reduce on Phoenix");
});

test("ownOrders keeps priced, cancellable orders on this market", () => {
  const orders = [
    order({ venueOrderId: "a" }),
    order({ venueOrderId: "b", venue: "pacifica" }),
    order({ venueOrderId: "c", status: "pending" }),
    order({ venueOrderId: "d", orderType: "stop_market", triggerPrice: 90, price: undefined }),
  ];
  expect(ownOrders(orders, market).map((o) => o.venueOrderId)).toEqual(["a"]);
});

test("perp position signed size", () => {
  const short: Position = { venue: "phoenix", kind: "perp", symbol: "SOL", side: "short", size: 8, entry: 1, mark: 1, uPnl: 0, margin: 1, equityUsd: 0 };
  expect(signedSize(perpPosition([short], market))).toBe(-8);
  expect(signedSize(undefined)).toBe(0);
});
