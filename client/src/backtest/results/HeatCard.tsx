import type { BacktestResult } from "@/gen";
import { formatSignedUsd } from "@/lib/format";
import { Card } from "./Card";
import { DAYS, SLOT_H, pnlHeat } from "./pnlHeat";

const hour = (slot: number) => `${String(slot * SLOT_H).padStart(2, "0")}:00`;

/** When the strategy made and lost money: PnL per entry weekday and 3-hour slot; stronger colour = bigger. */
export function HeatCard({ result }: { result: BacktestResult }) {
  const grid = pnlHeat(result.trades);
  const max = Math.max(...grid.flat().map((c) => Math.abs(c.pnl)));
  if (!max) return null;
  return (
    <Card title="PnL by entry time" caption="Your time zone">
      <table className="w-full table-fixed border-separate border-spacing-[3px] text-center text-[11px] tabular-nums">
        <thead className="text-faint">
          <tr>
            <th className="w-8" />
            {grid[0].map((_, i) => (
              <th key={i} scope="col" className="font-normal">
                {hour(i)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {grid.map((row, d) => (
            <tr key={d}>
              <th scope="row" className="text-left font-normal text-faint">
                {DAYS[d]}
              </th>
              {row.map((c, i) => (
                <td
                  key={i}
                  title={c.trades ? `${DAYS[d]} ${hour(i)}: ${formatSignedUsd(c.pnl)}, ${c.trades} trade${c.trades === 1 ? "" : "s"}` : undefined}
                  className="h-7 rounded-md bg-panel-2"
                  style={c.trades ? { backgroundColor: `color-mix(in oklab, var(--color-${c.pnl >= 0 ? "pos" : "neg"}) ${Math.round(12 + (Math.abs(c.pnl) / max) * 48)}%, var(--color-panel-2))` } : undefined}
                >
                  {c.trades ? formatSignedUsd(c.pnl, 0) : ""}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </Card>
  );
}
