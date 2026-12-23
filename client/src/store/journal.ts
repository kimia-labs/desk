import { create } from "zustand";
import { persist } from "zustand/middleware";
import { persistStorage } from "@/lib/persist";
import type { Fill, JournalEntry, OrderResult, OrderSide, Venue } from "@/model";

/** Known at submit, before the order leaves: the pre-trade prices the execution report measures against. */
export type SubmitNote = Pick<JournalEntry, "venue" | "market" | "side" | "preMid" | "preMark" | "quote">;

export type Annotation = Pick<JournalEntry, "notes" | "tags">;

export type JournalRow = { key: string; at: number; venue: Venue; symbol: string; side: OrderSide; size: number; px: number; fee: number; pnl?: number };

type JournalStore = {
  entries: JournalEntry[];
  /** By row key, so venue fills can carry notes too. */
  notes: Record<string, Annotation>;
  annotate: (key: string, patch: Annotation) => void;
};

export const useJournal = create<JournalStore>()(
  persist(
    (set) => ({
      entries: [],
      notes: {},
      annotate: (key, patch) => set((s) => ({ notes: { ...s.notes, [key]: { ...s.notes[key], ...patch } } })),
    }),
    { name: "journal", storage: persistStorage, partialize: ({ entries, notes }) => ({ entries, notes }) },
  ),
);

const pending = new Map<string, SubmitNote>();

export function noteSubmit(clientId: string, note: SubmitNote): void {
  pending.set(clientId, note);
}

/** A filled result (ticket order or spot swap), joined with its note by `clientId`. */
export function record(result: OrderResult): void {
  const note = pending.get(result.clientId);
  if (!note || result.filledSize <= 0) return;
  pending.delete(result.clientId);
  const entry: JournalEntry = {
    ...note,
    id: result.clientId,
    at: Date.now(),
    size: result.filledSize,
    fillPx: result.avgPrice ?? note.quote?.refPx ?? 0,
    // shortcut: OrderResult has no fee; venue fills carry fee_usd, spot swap fees stay 0 until slice 12 reports them
    fee: 0,
    txSig: result.txSignature ?? undefined,
  };
  useJournal.setState((s) => ({ entries: [...s.entries, entry] }));
}

/** Realized USD PnL per spot sell, FIFO per mint; buy fees go into the lot cost. */
export function spotPnl(entries: JournalEntry[]): Map<string, number> {
  const lots = new Map<string, { size: number; px: number }[]>();
  const pnl = new Map<string, number>();
  for (const e of [...entries].filter((e) => e.venue === "solana").sort((a, b) => a.at - b.at)) {
    const queue = lots.get(e.market.symbol) ?? [];
    lots.set(e.market.symbol, queue);
    if (e.side === "buy") {
      queue.push({ size: e.size, px: e.fillPx + e.fee / e.size });
      continue;
    }
    let left = e.size;
    let realized = -e.fee;
    while (left > 0 && queue.length) {
      const lot = queue[0];
      const take = Math.min(left, lot.size);
      realized += take * (e.fillPx - lot.px);
      left -= take;
      lot.size -= take;
      if (lot.size <= 0) queue.shift();
    }
    pnl.set(e.id, realized);
  }
  return pnl;
}

/** Venue fills plus recorded fills from venues without a fills source, newest first. */
export function journalRows(fills: Fill[], entries: JournalEntry[], fillVenues: readonly Venue[]): JournalRow[] {
  const spot = spotPnl(entries);
  const fromFills = fills.map((f) => ({ key: `${f.venue}:${f.id}`, at: f.at, venue: f.venue, symbol: f.symbol, side: f.side, size: f.size, px: f.price, fee: f.feeUsd, pnl: f.pnlUsd }));
  const fromEntries = entries
    .filter((e) => !fillVenues.includes(e.venue))
    .map((e) => ({ key: e.id, at: e.at, venue: e.venue, symbol: e.market.symbol, side: e.side, size: e.size, px: e.fillPx, fee: e.fee, pnl: spot.get(e.id) }));
  return [...fromFills, ...fromEntries].sort((a, b) => b.at - a.at);
}
