import type { AlertRule } from "@/lib/alertRules";
import type { TpslLeg } from "@/lib/tradeActions";
import type { Position, Venue } from "@/model";

// What a price on the chart can be used for.

/** A stop entry waits for the price to come to it: above the last price it buys, below it sells. */
export const stopSideAt = (price: number, last: number | undefined) => (last === undefined || price === last ? null : price > last ? ("long" as const) : ("short" as const));

/** Phoenix triggers only close a position (crates/phoenix refuses the rest). */
export const hasStopEntries = (venue: Venue) => venue === "hyperliquid" || venue === "pacifica";

/** The exit a price is for this position: the losing side of the mark stops it, the winning side takes profit. */
export function exitLegAt(p: Pick<Position, "side" | "mark">, price: number): TpslLeg | null {
  if (!(p.mark > 0) || price === p.mark) return null;
  return price > p.mark === (p.side === "long") ? "takeProfit" : "stopLoss";
}

export type PriceRule = Extract<AlertRule, { kind: "price" }>;

/** Rings when the price gets to `px` from where it is now; null while the last price is unknown or already there. */
export function alertAt(px: number, last: number | undefined): Pick<PriceRule, "px" | "above"> | null {
  return last === undefined || !(px > 0) || px === last ? null : { px, above: px > last };
}
