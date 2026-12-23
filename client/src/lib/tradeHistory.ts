import type { VenueHistory } from "@/gen";
import { afterFee } from "@/lib/fills";
import { cell } from "@/lib/tradesCsv";
import { VENUE_LABEL, type Fill, type JournalEntry, type OrderSide, type Venue } from "@/model";
import { spotPnl } from "@/store/journal";

/** `from` and `to` are unix ms, `to` not included. "all" and undefined: no limit. */
export type TradeFilter = { venue: Venue | "all"; symbol: string; from?: number; to?: number };

type Row = { venue: Venue; symbol: string; at: number };

export const passes = (r: Row, f: TradeFilter) =>
  (f.venue === "all" || r.venue === f.venue) && (f.symbol === "all" || r.symbol === f.symbol) && (f.from === undefined || r.at >= f.from) && (f.to === undefined || r.at < f.to);

/** "2026-03", UTC. */
export const monthOf = (at: number) => new Date(at).toISOString().slice(0, 7);

/** 00:00 UTC of a date field, or undefined while it is empty. */
export const dayStart = (date: string) => (date ? Date.parse(`${date}T00:00:00Z`) : undefined);

export type MonthPnl = {
  month: string;
  /** Closed perp trades, after fees. */
  realized: number;
  funding: number;
  spot: number;
  /** Spot sales left out: what the tokens cost isn't known. */
  unknown: number;
  net: number;
  /** Trades or funding of this month may be missing. */
  isPartial: boolean;
};

/** What each UTC month made, newest first. Same parts as `periodPnl`, without open positions. */
export function monthlyPnl(history: VenueHistory[], entries: JournalEntry[], filter: TradeFilter): MonthPnl[] {
  const months = new Map<string, MonthPnl>();
  const at = (t: number) => {
    const month = monthOf(t);
    let m = months.get(month);
    if (!m) months.set(month, (m = { month, realized: 0, funding: 0, spot: 0, unknown: 0, net: 0, isPartial: false }));
    return m;
  };
  for (const v of history) {
    for (const f of v.fills) if (passes(f, filter)) at(f.at).realized += afterFee(f).pnlUsd ?? 0;
    for (const f of v.funding) if (passes({ ...f, venue: v.venue }, filter)) at(f.at).funding += f.payoutUsd;
  }
  const spot = spotPnl(entries);
  for (const e of entries) {
    if (!spot.has(e.id) || !passes({ venue: e.venue, symbol: e.market.symbol, at: e.at }, filter)) continue;
    const pnl = spot.get(e.id);
    if (pnl == null) at(e.at).unknown++;
    else at(e.at).spot += pnl;
  }
  const missingUntil = Math.max(0, ...history.filter((v) => filter.venue === "all" || v.venue === filter.venue).map((v) => Math.max(v.from ?? Infinity, v.fundingFrom ?? Infinity)));
  return [...months.values()]
    .map((m) => ({ ...m, net: m.realized + m.funding + m.spot, isPartial: Date.parse(`${m.month}-01T00:00:00Z`) < missingUntil }))
    .sort((a, b) => (a.month < b.month ? 1 : -1));
}

export type TaxRow = Row & {
  type: "Closed trade" | "Spot sale" | "Fees and funding, nothing closed";
  side?: OrderSide;
  size?: number;
  price?: number;
  proceeds?: number;
  cost?: number;
  /** With the fees of the opening trades since the last close. */
  fee: number;
  /** Paid (negative) or received since the last close. */
  funding: number;
  /** Undefined: the cost isn't known. */
  pnl?: number;
  id?: string;
  txSig?: string;
};

/** A fill that only opened: it made nothing but may have cost a fee. */
function onlyOpened(f: Fill): boolean {
  const pnl = f.pnlUsd ?? 0;
  return pnl === 0 || (f.venue === "pacifica" && Math.abs(pnl + f.feeUsd) < 1e-9);
}

/**
 * One row per trade that realised a result, oldest first. Opening fees and funding go to the next
 * close of that market in the same month; with none, they get a row of their own, so the rows of a
 * month add up to its `monthlyPnl`.
 */
export function taxRows(history: VenueHistory[], entries: JournalEntry[], filter: TradeFilter): TaxRow[] {
  const out: TaxRow[] = [];
  for (const v of history) {
    type Event = { at: number; symbol: string; fill?: Fill; funding: number };
    const events: Event[] = [...v.fills.map((fill) => ({ at: fill.at, symbol: fill.symbol, fill, funding: 0 })), ...v.funding.map((f) => ({ at: f.at, symbol: f.symbol, funding: f.payoutUsd }))].sort((a, b) => a.at - b.at);
    const held = new Map<string, { at: number; symbol: string; fee: number; funding: number }>();
    for (const e of events) {
      const key = `${e.symbol}|${monthOf(e.at)}`;
      const h = held.get(key) ?? { at: e.at, symbol: e.symbol, fee: 0, funding: 0 };
      h.at = e.at;
      h.funding += e.funding;
      held.set(key, h);
      if (!e.fill) continue;
      const net = afterFee(e.fill).pnlUsd ?? 0;
      if (onlyOpened(e.fill)) {
        h.fee -= net;
        continue;
      }
      const { side, size, price, feeUsd, id, txSig } = e.fill;
      const gross = net + feeUsd;
      const notional = size * price;
      // a short is sold first: its close is what was paid
      const [proceeds, cost] = side === "sell" ? [notional, notional - gross] : [notional + gross, notional];
      out.push({ type: "Closed trade", venue: v.venue, symbol: e.symbol, at: e.at, side, size, price, proceeds, cost, fee: feeUsd + h.fee, funding: h.funding, pnl: net - h.fee + h.funding, id, txSig });
      held.delete(key);
    }
    for (const h of held.values())
      if (h.fee !== 0 || h.funding !== 0) out.push({ type: "Fees and funding, nothing closed", venue: v.venue, symbol: h.symbol, at: h.at, fee: h.fee, funding: h.funding, pnl: h.funding - h.fee });
  }
  const spot = spotPnl(entries);
  for (const e of entries) {
    if (!spot.has(e.id)) continue;
    const pnl = spot.get(e.id) ?? undefined;
    const proceeds = e.size * e.fillPx;
    out.push({ type: "Spot sale", venue: e.venue, symbol: e.market.symbol, at: e.at, side: "sell", size: e.size, price: e.fillPx, proceeds, cost: pnl === undefined ? undefined : proceeds - e.fee - pnl, fee: e.fee, funding: 0, pnl, id: e.id, txSig: e.txSig });
  }
  return out.filter((r) => passes(r, filter)).sort((a, b) => a.at - b.at);
}

const TAX_COLUMNS = ["time_utc", "type", "venue", "market", "symbol", "side", "size", "price", "proceeds_usd", "cost_usd", "fee_usd", "funding_usd", "pnl_usd", "id", "tx_signature"];

/** RFC 4180, safe to open in a spreadsheet. Unknown values are empty. */
export function taxCsv(rows: TaxRow[], nameOf: (row: Row) => string): string {
  const lines = rows.map((r) => [new Date(r.at).toISOString(), r.type, VENUE_LABEL[r.venue], nameOf(r), r.symbol, r.side, r.size, r.price, r.proceeds, r.cost, r.fee, r.funding, r.pnl, r.id, r.txSig]);
  return [TAX_COLUMNS, ...lines].map((line) => `${line.map(cell).join(",")}\r\n`).join("");
}
