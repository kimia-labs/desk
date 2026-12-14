import type { TpslLeg } from "@/lib/tradeActions";
import type { Position, Side } from "@/model";

// Pure position helpers. % → trigger lives in lib/trading.ts (tpslTrigger, shared with the ticket).
// tpslError checks against the live mark (an open position), unlike the ticket's validateTpsl (entry).

/** TP above mark for longs, SL below; shorts the other way round. */
const triggersAbove = (side: Side, leg: TpslLeg) => (side === "long") === (leg === "takeProfit");

/** null when the trigger would not fire immediately against the current mark. */
export function tpslError(leg: TpslLeg, trigger: number, mark: number, side: Side): string | null {
  if (!(trigger > 0)) return "Enter a price above 0";
  const above = triggersAbove(side, leg);
  if (above ? trigger > mark : trigger < mark) return null;
  return `Must be ${above ? "above" : "below"} mark`;
}

/** |mark − liq| / mark as a fraction; null without a liquidation price. */
export function liqDistance(p: Pick<Position, "mark" | "liqPx">): number | null {
  if (!p.liqPx || !(p.mark > 0)) return null;
  return Math.abs(p.mark - p.liqPx) / p.mark;
}

/** Return on margin as a signed fraction; null without margin. */
export function roe(p: Pick<Position, "uPnl" | "margin">): number | null {
  return p.margin > 0 ? p.uPnl / p.margin : null;
}

/** Spot lives in the wallet's spot table, never in perps. */
export function splitPositions<T extends Pick<Position, "kind">>(rows: T[]) {
  return { perps: rows.filter((r) => r.kind === "perp"), predictions: rows.filter((r) => r.kind === "prediction") };
}
