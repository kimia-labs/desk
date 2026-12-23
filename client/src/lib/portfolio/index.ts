import type { EquityPoint, VenueFlows, VenueId } from "@/gen";
import type { Desk, Fill } from "@/model";

/** Venues whose results count: Jupiter bets report neither fills nor transfers, so they are shown apart. */
const counts = (venue: string) => venue !== "jupiter_predict";

const sum = <T>(xs: T[], f: (x: T) => number) => xs.reduce((s, x) => s + f(x), 0);

/** The equity log must hold open PnL from this close to the start of the period. */
const START_SLACK_MS = 3_600_000;

export type PeriodPnl = {
  /** Closed perp trades, after fees. */
  realized: number;
  funding: number;
  spot: number;
  /** How much open perp PnL moved in the period; undefined when the log doesn't reach its start. */
  openChange?: number;
  /** Open perp and prediction PnL now, since each position was opened. */
  perpsOpen: number;
  predictionsOpen: number;
  /** realized + funding + spot, plus openChange when it is known. */
  total: number;
};

/** Open perp PnL at `since` from the log, or undefined when a venue has nothing near it. */
function openAt(history: EquityPoint[], venues: string[], since: number): number | undefined {
  let total = 0;
  for (const venue of venues) {
    let near: { at: number; uPnl: number } | undefined;
    for (const p of history) {
      const v = p.venues.find((x) => x.venue === venue);
      if (v && Math.abs(v.at - since) <= START_SLACK_MS && (!near || Math.abs(v.at - since) < Math.abs(near.at - since))) near = v;
    }
    if (!near) return undefined;
    total += near.uPnl;
  }
  return total;
}

/**
 * What was made since `since` (unix ms; 0 = all time). `fills` carry PnL after fees (lib/fills).
 * `history` must start an hour before `since`.
 */
export function periodPnl(p: { desk: Desk; fills: Fill[]; flows: VenueFlows[]; spot: number; history: EquityPoint[]; since: number }): PeriodPnl {
  const realized = sum(p.fills, (f) => (f.at >= p.since ? (f.pnlUsd ?? 0) : 0));
  const funding = sum(p.flows, (v) => sum(v.funding ?? [], (f) => (f.at >= p.since ? f.payoutUsd : 0)));
  // a venue without an account (never linked, never funded) has no open PnL at either end
  const venues = p.desk.venues.filter((v) => counts(v.venue) && (v.collateralUsd != null || v.positions.length > 0));
  const perpsOpen = sum(venues, (v) => v.uPnl);
  const start = p.since === 0 ? 0 : openAt(p.history, venues.map((v) => v.venue), p.since);
  const openChange = start === undefined ? undefined : perpsOpen - start;
  return {
    realized,
    funding,
    spot: p.spot,
    openChange,
    perpsOpen,
    predictionsOpen: sum(p.desk.venues.filter((v) => !counts(v.venue)), (v) => v.uPnl),
    total: realized + funding + p.spot + (openChange ?? 0),
  };
}

export type EquityChange = {
  /** Equity change less the money that was moved in or out. */
  pnl: number;
  /** Net deposits (positive) or withdrawals over the range. */
  moved: number;
  /** Venues whose deposits and withdrawals couldn't be read: left out of both. */
  unknown: VenueId[];
};

/** First to last point, venue by venue. Jupiter bets are paid from the wallet, so they are left out. */
export function equityChange(points: EquityPoint[], flows: VenueFlows[]): EquityChange {
  const ends = new Map<VenueId, { first: EquityPoint["venues"][number]; last: EquityPoint["venues"][number] }>();
  for (const p of points)
    for (const v of p.venues) {
      const e = ends.get(v.venue);
      ends.set(v.venue, { first: e?.first ?? v, last: v });
    }
  const out: EquityChange = { pnl: 0, moved: 0, unknown: [] };
  for (const [venue, { first, last }] of ends) {
    if (!counts(venue)) continue;
    const transfers = flows.find((f) => f.venue === venue)?.transfers;
    if (!transfers) {
      out.unknown.push(venue);
      continue;
    }
    const moved = sum(transfers, (t) => (t.at > first.at && t.at <= last.at ? t.usd : 0));
    out.moved += moved;
    out.pnl += last.equityUsd - first.equityUsd - moved;
  }
  return out;
}
