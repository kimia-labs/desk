import { expect, test } from "bun:test";
import { groupLevels, holdRows, inQuote, withTotals } from "./book";

test("groupLevels merges venues at one price; largest contributor first", () => {
  const levels = [
    { price: 196.41, size: 2, venue: "phoenix" as const },
    { price: 196.41, size: 5, venue: "pacifica" as const },
    { price: 196.4, size: 1, venue: "phoenix" as const },
  ];
  expect(groupLevels(levels, 0.01, false)).toEqual([
    { price: 196.41, size: 7, venue: "pacifica", venues: ["pacifica", "phoenix"] },
    { price: 196.4, size: 1, venue: "phoenix", venues: ["phoenix"] },
  ]);
});

test("groupLevels buckets to step: bids round down, asks up, best first", () => {
  const bids = groupLevels([{ price: 10.07, size: 1, venue: "phoenix" }, { price: 10.12, size: 1, venue: "phoenix" }], 0.1, false);
  expect(bids.map((l) => Number(l.price.toFixed(1)))).toEqual([10.1, 10]);
  const asks = groupLevels([{ price: 10.07, size: 1, venue: "phoenix" }, { price: 10.12, size: 1, venue: "phoenix" }], 0.1, true);
  expect(asks.map((l) => Number(l.price.toFixed(1)))).toEqual([10.1, 10.2]);
});

test("withTotals accumulates from best", () => {
  const rows = withTotals(groupLevels([{ price: 1, size: 2, venue: "phoenix" }, { price: 2, size: 3, venue: "phoenix" }], 1, true));
  expect(rows.map((r) => r.total)).toEqual([2, 5]);
});

test("inQuote totals notional, not base size × best price", () => {
  const rows = withTotals(inQuote(groupLevels([{ price: 10, size: 2, venue: "phoenix" }, { price: 20, size: 1, venue: "phoenix" }], 1, true)));
  expect(rows.map((r) => r.total)).toEqual([20, 40]);
});

test("holdRows: prices stay under the pointer, sizes and totals are live, a gone price reads 0", () => {
  const rows = (levels: [number, number][]) => withTotals(groupLevels(levels.map(([price, size]) => ({ price, size, venue: "phoenix" as const })), 1, false));
  const held = rows([[10, 1], [9, 2], [8, 3]]);
  const live = rows([[12, 7], [10, 4], [8, 5]]);
  expect(holdRows(held, live).map((r) => [r.price, r.size, r.total])).toEqual([[10, 4, 4], [9, 0, 4], [8, 5, 9]]);
  expect(holdRows([], live)).toEqual(live);
});
