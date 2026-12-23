import { expect, test } from "bun:test";
import { estLiq } from "@/lib/trading";
import type { Position } from "@/model";
import { liqWithMargin, marginMoveError } from "./isolatedMargin";

const p = { venue: "hyperliquid", kind: "perp", symbol: "SOL", side: "long", size: 10, entry: 100, mark: 100, uPnl: 0, margin: 100, equityUsd: 100, marginMode: "isolated", liqPx: 900 / 9.75 } as Position;
const estimate = (q: Position) =>
  estLiq({ account: { venue: q.venue, status: "ok", equityUsd: 5_000, uPnl: 0, positions: [q], openOrders: [] }, maintOf: () => 0.025, symbol: "SOL", side: "long", size: 0, price: q.mark });

test("more margin moves the liquidation price away, less brings it closer", () => {
  // 100 + 50 + 10(x - 100) = 0.25x
  expect(liqWithMargin(p, 50, estimate)).toBeCloseTo(850 / 9.75, 6);
  expect(liqWithMargin(p, -50, estimate)).toBeCloseTo(950 / 9.75, 6);
  // the venue has another number for it: no guess
  expect(liqWithMargin({ ...p, liqPx: 60 }, 50, estimate)).toBeUndefined();
});

test("what can't be moved", () => {
  expect(marginMoveError(p, 0, 10)).toBe("Enter an amount");
  expect(marginMoveError(p, 20, 10)).toBe("Not enough available");
  expect(marginMoveError(p, -100, 10)).toBe("More than the position holds");
  expect(marginMoveError({ ...p, venue: "pacifica" }, -5, 10)).toBe("Only adding is possible here");
  expect(marginMoveError(p, -5, 10)).toBeNull();
});
