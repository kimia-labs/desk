import { expect, test } from "bun:test";
import type { BtTrade } from "@/gen";
import { pnlHeat } from "./pnlHeat";

const at = (day: number, hour: number) => new Date(2026, 5, day, hour).getTime() / 1000; // 1 June 2026 = Monday
const trade = (entryTime: number, pnl: number, open = false) => ({ entryTime, pnl, ...(open ? {} : { exitTime: entryTime + 60 }) }) as BtTrade;

test("sums closed trades by entry weekday and 3h slot; open trades are left out", () => {
  const g = pnlHeat([trade(at(1, 0), 10), trade(at(1, 2), -4), trade(at(7, 23), 5), trade(at(1, 0), 99, true)]);
  expect(g[0][0]).toEqual({ pnl: 6, trades: 2 });
  expect(g[6][7]).toEqual({ pnl: 5, trades: 1 });
  expect(g.flat().reduce((n, c) => n + c.trades, 0)).toBe(3);
});
