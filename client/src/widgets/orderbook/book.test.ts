import { expect, test } from "bun:test";
import { groupLevels, inQuote, withTotals } from "./book";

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
