import { expect, test } from "bun:test";
import type { EquityPoint, VenueFlows } from "@/gen";
import type { Desk, Fill } from "@/model";
import { equityChange, periodPnl } from "./index";

const HOUR = 3_600_000;
const venue = (name: string, uPnl: number) => ({ venue: name, status: "ok", equityUsd: 100, uPnl, openOrders: [], positions: [], collateralUsd: 100 });
const desk = { totalEquityUsd: 0, uPnl: 0, venues: [venue("pacifica", 30), venue("jupiter_predict", 3)] } as unknown as Desk;
const fill = (pnlUsd: number | undefined, at: number) => ({ id: String(at), venue: "pacifica", feeUsd: 0, pnlUsd, at }) as Fill;
const point = (time: number, venues: [string, number, number, number?][]) =>
  ({ time, totalEquityUsd: 0, uPnl: 0, venues: venues.map(([name, equityUsd, uPnl, at = time]) => ({ venue: name, equityUsd, uPnl, at })) }) as EquityPoint;
const flows = (transfers: [number, number][] | null, funding: [number, number][] | null = []) =>
  [{ venue: "pacifica", transfers: transfers?.map(([at, usd]) => ({ at, usd })) ?? null, funding: funding?.map(([at, payoutUsd]) => ({ at, payoutUsd, symbol: "SOL", positionSize: 1 })) ?? null }] as VenueFlows[];

test("a period counts only what open PnL moved in it, not all of it", () => {
  const since = 100 * HOUR;
  const r = periodPnl({
    desk,
    fills: [fill(7, since), fill(50, since - 1), fill(undefined, since + 1)],
    flows: flows([], [[since, -2], [since - 1, 99]]),
    spot: 4,
    history: [point(since - 2 * HOUR, [["pacifica", 1, 999]]), point(since - 60_000, [["pacifica", 1, 25]]), point(since + HOUR, [["pacifica", 1, 1]])],
    since,
  });
  expect(r).toEqual({ realized: 7, funding: -2, spot: 4, openChange: 5, perpsOpen: 30, predictionsOpen: 3, total: 14 });
});

test("without a log at the start, open PnL stays out of the total", () => {
  const r = periodPnl({ desk, fills: [fill(7, 200 * HOUR)], flows: [], spot: 0, history: [point(150 * HOUR, [["pacifica", 1, 25]])], since: 100 * HOUR });
  expect(r.openChange).toBeUndefined();
  expect(r.total).toBe(7);
  expect(periodPnl({ desk, fills: [], flows: [], spot: 0, history: [], since: 0 }).total).toBe(30);
});

test("deposits and withdrawals are not profit", () => {
  const points = [point(10, [["pacifica", 100, 0]]), point(20, [["pacifica", 100, 0, 10], ["phoenix", 50, 0]]), point(40, [["pacifica", 612, 0], ["phoenix", 50, 0, 20]])];
  expect(equityChange(points, [...flows([[5, 100], [30, 500]]), { venue: "phoenix", transfers: [], funding: [] }])).toEqual({ pnl: 12, moved: 500, unknown: [] });
  // Phoenix's history couldn't be read: named, not guessed
  expect(equityChange(points, flows([[30, 500]]))).toEqual({ pnl: 12, moved: 500, unknown: ["phoenix"] });
});
