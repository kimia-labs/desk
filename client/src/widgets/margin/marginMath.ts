import type { Position, VenueAccount } from "@/model";
import { liqDistance } from "@/widgets/positions/positionMath";

export type Health = "ok" | "warn" | "danger";

/** Margin used as % of equity at which the bar turns amber / red. */
export const USAGE_WARN_PCT = 50;
export const USAGE_DANGER_PCT = 80;
/** Mark-to-liquidation distance (fraction of mark) at which a position turns amber / red. */
export const LIQ_WARN_DISTANCE = 0.15;
export const LIQ_DANGER_DISTANCE = 0.05;

/** Margin used as % of equity, clamped to 0–100; null without equity. */
export function marginUsagePct(account: Pick<VenueAccount, "equityUsd" | "marginUsedUsd">): number | null {
  if (!(account.equityUsd > 0)) return null;
  return Math.min(100, Math.max(0, ((account.marginUsedUsd ?? 0) / account.equityUsd) * 100));
}

export function usageHealth(pct: number): Health {
  if (pct >= USAGE_DANGER_PCT) return "danger";
  if (pct >= USAGE_WARN_PCT) return "warn";
  return "ok";
}

export function liqHealth(distance: number): Health {
  if (distance <= LIQ_DANGER_DISTANCE) return "danger";
  if (distance <= LIQ_WARN_DISTANCE) return "warn";
  return "ok";
}

export type AtRisk = { position: Position; distance: number };

/** Perp closest to liquidation; null when no position reports a liq price. */
export function closestToLiquidation(positions: Position[]): AtRisk | null {
  let worst: AtRisk | null = null;
  for (const position of positions) {
    if (position.kind !== "perp") continue;
    const distance = liqDistance(position);
    if (distance !== null && (worst === null || distance < worst.distance)) worst = { position, distance };
  }
  return worst;
}
