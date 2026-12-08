import { expect, test } from "bun:test";
import type { BookLevel } from "@/widgets/orderbook/book";
import type { OpenOrder } from "@/model";
import { buildLadder, formatCompact, MAX_ROWS_EACH_SIDE, maxRowSize, ordersByBucket } from "./ladder";

const level = (price: number, size: number): BookLevel => ({ price, size, venue: "phoenix", venues: ["phoenix"] });

test("buildLadder fills every tick between deepest ask and deepest bid, mid centred", () => {
  const bids = [level(9, 2), level(7, 1)];
  const asks = [level(12, 3), level(13, 4)];
  const { rows, midIndex } = buildLadder(bids, asks, 1);
  expect(rows.map((r) => r.price)).toEqual([13, 12, 11, 10, 9, 8, 7]);
  expect(rows[midIndex].price).toBe(11);
  expect(rows.find((r) => r.isBestAsk)?.ask).toBe(3);
  expect(rows.find((r) => r.isBestBid)?.bid).toBe(2);
  expect(rows.find((r) => r.price === 8)).toMatchObject({ bid: undefined, ask: undefined });
  expect(maxRowSize(rows)).toBe(4);
});

test("buildLadder works on fractional steps and one-sided books", () => {
  const { rows, midIndex } = buildLadder([level(0.3, 1), level(0.1, 1)], [], 0.1);
  expect(rows.map((r) => Number(r.price.toFixed(1)))).toEqual([0.3, 0.2, 0.1]);
  expect(midIndex).toBe(0);
});

test("buildLadder caps rows each side of mid", () => {
  const { rows, midIndex } = buildLadder([level(1000, 1), level(1, 1)], [level(1001, 1), level(5000, 1)], 1);
  expect(rows.length).toBe(MAX_ROWS_EACH_SIDE * 2 + 1);
  expect(midIndex).toBe(MAX_ROWS_EACH_SIDE);
});

test("ordersByBucket sums own orders per side; formatCompact shortens", () => {
  const o = (side: "buy" | "sell", price: number, size: number, id: string): OpenOrder => ({ venue: "phoenix", symbol: "SOL", side, price, size, status: "open", orderType: "limit", venueOrderId: id });
  const byBucket = ordersByBucket([o("buy", 9.4, 1, "a"), o("buy", 9, 2, "b"), o("sell", 11.2, 3, "c")], 1);
  expect(byBucket.get(9)).toMatchObject({ buy: 3, sell: 0 });
  expect(byBucket.get(9)?.orders.map((x) => x.venueOrderId)).toEqual(["a", "b"]);
  expect(byBucket.get(12)).toMatchObject({ buy: 0, sell: 3 });
  expect(formatCompact(3500)).toBe("3.50K");
  expect(formatCompact(2_100_000)).toBe("2.10M");
  expect(formatCompact(12.5)).toBe("12.50");
});

test("buildLadder on an empty book has no rows", () => {
  expect(buildLadder([], [], 1)).toEqual({ rows: [], midIndex: 0 });
});
