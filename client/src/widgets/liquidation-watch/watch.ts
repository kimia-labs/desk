import type { Position } from "@/model";
import { LIQ_WARN_DISTANCE } from "@/widgets/margin/marginMath";
import { liqDistance } from "@/widgets/positions/positionMath";

const REARM_DISTANCE = LIQ_WARN_DISTANCE + 0.02;

export type WatchRow = { key: string; position: Position; distance: number };

/** Perps with a liq price, closest to liquidation first. */
export function watchRows(positions: Position[]): WatchRow[] {
  const rows: WatchRow[] = [];
  for (const position of positions) {
    if (position.kind !== "perp") continue;
    const distance = liqDistance(position);
    if (distance !== null) rows.push({ key: `${position.venue}:${position.symbol}:${position.side}`, position, distance });
  }
  return rows.sort((a, b) => a.distance - b.distance);
}

/** Rows that just crossed into the warn zone; `alerted` holds keys disarmed until they climb past the re-arm distance. */
export function crossings(rows: WatchRow[], alerted: ReadonlySet<string>): { fire: WatchRow[]; alerted: Set<string> } {
  const fire: WatchRow[] = [];
  const next = new Set<string>();
  for (const row of rows) {
    if (alerted.has(row.key)) {
      if (row.distance <= REARM_DISTANCE) next.add(row.key);
    } else if (row.distance <= LIQ_WARN_DISTANCE) {
      fire.push(row);
      next.add(row.key);
    }
  }
  return { fire, alerted: next };
}
