import type { Desk, Fill, LpPosition } from "@/model";

export type PeriodPnl = { perps: number; predictions: number; realized: number; lp: number; total: number };

const sum = <T>(xs: T[], f: (x: T) => number) => xs.reduce((s, x) => s + f(x), 0);

/** Open uPnL + fills realized since `since` (unix ms) + LP. Wallet PnL is all-time, so never an input. */
export function periodPnl(desk: Desk, fills: Fill[], lp: LpPosition[], since: number): PeriodPnl {
  const positions = desk.venues.flatMap((v) => v.positions);
  const predictions = sum(positions, (p) => (p.kind === "prediction" ? p.uPnl : 0));
  const perps = sum(positions, (p) => (p.kind === "prediction" ? 0 : p.uPnl));
  const realized = sum(fills, (f) => (f.at >= since ? (f.pnlUsd ?? 0) : 0));
  // shortcut: value − deposited stands in for IL (also carries price move), swap for lib/lp IL once #84 lands
  const lpPnl = sum(lp, (p) => (p.feesUsd ?? 0) + (p.valueUsd !== undefined && p.depositedUsd !== undefined ? p.valueUsd - p.depositedUsd : 0));
  return { perps, predictions, realized, lp: lpPnl, total: perps + predictions + realized + lpPnl };
}
