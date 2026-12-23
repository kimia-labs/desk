import type { AlgoSpec, AlgoState, AlgoStatus } from "@/gen";
import { VENUE_LABEL, type Desk, type Position } from "@/model";
import { TYPE_INFO } from "@/widgets/order-ticket/orderTypes";

const ACTIVE: AlgoStatus[] = ["running", "paused"];

export const isActive = (a: AlgoState) => ACTIVE.includes(a.status);

/** Filled share 0–100 (0 when the size is unknown). */
export function algoProgress(a: AlgoState) {
  const size = Number(a.spec.size);
  return size > 0 ? Math.min(100, (Number(a.filled) / size) * 100) : 0;
}

/** Running and paused first, then the most recently changed. */
export function sortAlgos(list: AlgoState[]) {
  return [...list].sort((a, b) => Number(isActive(b)) - Number(isActive(a)) || b.updatedAt - a.updatedAt);
}

export function algoName(s: AlgoSpec) {
  // side = the closing side
  if (s.kind.type === "trail") return `Trailing stop ${s.kind.distanceBps / 100}% ${s.symbol} ${s.side === "sell" ? "long" : "short"}`;
  return `${TYPE_INFO[s.kind.type].name} ${s.side === "buy" ? "Buy" : "Sell"} ${s.size} ${s.symbol}`;
}

/** What to tell the user when an algo that ran stopped by itself; null = nothing. */
export function endedText(a: AlgoState, before: AlgoStatus | undefined): string | null {
  if (before !== "running" || !a.message) return null;
  if (a.status === "failed") return `${algoName(a.spec)} stopped: ${a.message}`;
  return a.status === "paused" ? `${algoName(a.spec)} paused: ${a.message}` : null;
}

export type Guard = { text: string; isSafe: boolean };

/** What the venue holds for the algo's positions now: a stop-loss there works with Desk locked or closed. Null = nothing to protect. */
export function stopGuard({ spec }: AlgoState, desk: Desk | null): Guard | null {
  const account = desk?.venues.find((v) => v.venue === spec.venue);
  const isTrail = spec.kind.type === "trail";
  const venue = VENUE_LABEL[spec.venue];
  if (account?.status !== "ok") return { text: `Stop-loss unknown: no fresh data from ${venue}`, isSafe: false };
  const held = account.positions.filter((p) => p.symbol === spec.symbol && (!isTrail || p.side === (spec.side === "sell" ? "long" : "short")));
  if (held.length === 0) return isTrail ? { text: "Position closed", isSafe: true } : null;
  const line = (p: Position) => (p.stopLoss == null ? `No stop-loss on your ${p.symbol} ${p.side}` : `Stop-loss ${p.stopLoss} on ${venue} protects your ${p.symbol} ${p.side}`);
  return { text: held.map(line).join(". "), isSafe: held.every((p) => p.stopLoss != null) };
}

const AFTER_LOCK: Record<AlgoStatus, string> = {
  running: "waited while locked, runs again",
  paused: "paused, resume it in Algos",
  done: "finished",
  cancelled: "cancelled",
  failed: "stopped",
};

/** One line per algo after an unlock: what it does now and what protects the position. */
export function unlockLines(list: AlgoState[], desk: Desk | null): string[] {
  return list.map((a) => {
    const reason = a.status === "failed" && a.message ? `: ${a.message}` : "";
    return [`${algoName(a.spec)} ${AFTER_LOCK[a.status]}${reason}`, stopGuard(a, desk)?.text].filter(Boolean).join(". ");
  });
}
