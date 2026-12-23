import type { BtTrade } from "@/gen";

export const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
export const SLOT_H = 3;
export type HeatCell = { pnl: number; trades: number };

/** Closed trades' PnL by entry weekday (Mon first) and 3-hour slot, in the user's time zone. */
export function pnlHeat(trades: BtTrade[]): HeatCell[][] {
  const grid = DAYS.map(() => Array.from({ length: 24 / SLOT_H }, (): HeatCell => ({ pnl: 0, trades: 0 })));
  for (const t of trades) {
    if (t.exitTime === undefined) continue;
    const d = new Date(t.entryTime * 1000);
    const cell = grid[(d.getDay() + 6) % 7][Math.floor(d.getHours() / SLOT_H)];
    cell.pnl += t.pnl;
    cell.trades += 1;
  }
  return grid;
}
