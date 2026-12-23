import type { Position, Venue } from "@/model";

/** Pacifica's API only adds. */
export const canTakeOut = (venue: Venue) => venue !== "pacifica";

/** Why `usd` (below 0 = out) can't be moved. How much must stay is the venue's rule: it refuses the rest. */
export function marginMoveError(p: Position, usd: number, free: number | undefined): string | null {
  if (usd === 0) return "Enter an amount";
  if (usd > 0) return free !== undefined && usd > free ? "Not enough available" : null;
  if (!canTakeOut(p.venue)) return "Only adding is possible here";
  return -usd >= p.equityUsd ? "More than the position holds" : null;
}

/** Liquidation price with that much more margin; undefined when our number for the position now isn't the venue's. */
export function liqWithMargin(p: Position, usd: number, estimate: (p: Position) => number | null | undefined): number | null | undefined {
  if (estimate(p) === undefined) return undefined;
  return estimate({ ...p, equityUsd: p.equityUsd + usd, liqPx: undefined });
}
