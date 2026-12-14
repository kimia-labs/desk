import { expect, test } from "bun:test";
import type { Desk, Fill, LpPosition, Position } from "@/model";
import { periodPnl } from "./index";

const pos = (p: Partial<Position>) => ({ venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 1, mark: 1, uPnl: 0, margin: 0, equityUsd: 0, ...p }) as Position;
const desk = {
  totalEquityUsd: 0,
  uPnl: 0,
  venues: [
    { venue: "pacifica", status: "ok", equityUsd: 0, uPnl: 0, openOrders: [], positions: [pos({ uPnl: 10 }), pos({ uPnl: -4 })] },
    { venue: "jupiter_predict", status: "ok", equityUsd: 0, uPnl: 0, openOrders: [], positions: [pos({ kind: "prediction", side: "yes", uPnl: 3 })] },
  ],
} as Desk;
const fill = (pnlUsd: number | undefined, at: number) => ({ id: String(at), venue: "pacifica", symbol: "SOL", side: "sell", price: 1, size: 1, feeUsd: 0, pnlUsd, at }) as Fill;
const lp = [
  { feesUsd: 2, valueUsd: 105, depositedUsd: 100 },
  { feesUsd: 1 },
] as LpPosition[];

test("periodPnl: sums perps, predictions, period fills and LP across kinds", () => {
  const r = periodPnl(desk, [fill(7, 100), fill(50, 99), fill(undefined, 200)], lp, 100);
  expect(r).toEqual({ perps: 6, predictions: 3, realized: 7, lp: 8, total: 24 });
});

test("periodPnl: empty desk is zero", () => {
  expect(periodPnl({ totalEquityUsd: 0, uPnl: 0, venues: [] }, [], [], 0).total).toBe(0);
});
