import { useMemo } from "react";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import { persistStorage } from "@/lib/persist";
import { source } from "@/data/source";
import { FILL_LIMIT } from "@/lib/fills";
import { SOL_MINT, USDC_MINT } from "@/lib/risk/exposure";
import type { Fill, JournalEntry, OpenOrder, OrderAnswer, OrderRequest, OrderSide, SentOrder, SpotQuote, Venue, WalletStatus } from "@/model";
import type { MoveOutcome, OrderFrom, SwapCheck } from "@/gen";
import { useAccount } from "@/store/account";
import { STALE_AFTER_MS, useMarket } from "@/store/market";

/** Known at submit, before the order leaves: the pre-trade prices the execution report measures against. */
export type SubmitNote = Pick<JournalEntry, "venue" | "market" | "side" | "preMid" | "preMark" | "quote">;

export type Annotation = Pick<JournalEntry, "notes" | "tags">;

/** `fee` undefined = not known. `id` is the venue's fill or order id where there is one. */
export type JournalRow = { key: string; id: string; txSig?: string; at: number; venue: Venue; symbol: string; side: OrderSide; size: number; px: number; fee?: number; /** null = cost unknown */ pnl?: number | null };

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

/** Entries from before they named their wallet belong to the oldest one here: there was only one. */
export function claimOldEntries({ wallets }: WalletStatus): void {
  const owner = wallets[0]?.pubkey;
  if (!owner || useJournal.getState().entries.every((e) => e.wallet)) return;
  useJournal.setState((s) => ({ entries: s.entries.map((e) => (e.wallet ? e : { ...e, wallet: owner })) }));
}
const claimNow = () => useJournal.persist.hasHydrated() && claimOldEntries(useAccount.getState().wallet);
useJournal.persist.onFinishHydration(claimNow);
useAccount.subscribe((s, prev) => void (s.wallet !== prev.wallet && claimNow()));

export const entriesOf = (entries: JournalEntry[], wallet?: string) => entries.filter((e) => e.wallet === wallet);

/** What the wallet on screen traded. */
export function useWalletEntries(): JournalEntry[] {
  const entries = useJournal((s) => s.entries);
  const pubkey = useAccount((s) => s.wallet.pubkey);
  return useMemo(() => entriesOf(entries, pubkey), [entries, pubkey]);
}

const pending = new Map<string, SubmitNote & Pick<JournalEntry, "wallet">>();

export function noteSubmit(clientId: string, note: SubmitNote): void {
  pending.set(clientId, { ...note, wallet: useAccount.getState().wallet.pubkey });
}

/** Mid of a live book, and the mark, just before an order leaves. */
function preTrade(venue: Venue, order: OrderRequest): Pick<SubmitNote, "preMid" | "preMark"> {
  const { books, tickers } = useMarket.getState();
  const id = `${venue}:${order.symbol}`;
  const mark = tickers[id]?.mark;
  // prediction markets quote Yes; a No share is worth the rest of the dollar
  if (order.outcome) return { preMark: mark && order.outcome === "no" ? 1 - mark : mark };
  const book = books[id];
  const [bid, ask] = [book?.bids[0]?.price, book?.asks[0]?.price];
  const isLive = book !== undefined && Date.now() - book.updatedAt < STALE_AFTER_MS;
  return { preMid: isLive && bid && ask ? (bid + ask) / 2 : undefined, preMark: mark };
}

/** `source.placeOrder` for orders sent outside the ticket: notes the pre-trade price and records the fill. */
export async function sendOrder(venue: Venue, order: OrderRequest, from: OrderFrom): Promise<SentOrder> {
  noteSubmit(order.clientId, { venue, market: { venue, symbol: order.symbol }, side: order.side, ...preTrade(venue, order) });
  const result = await source.placeOrder(venue, order, from);
  record(result);
  return result;
}

/** `source.moveOrder` with the same pre-trade note and record. */
export async function sendMove(order: OpenOrder, req: OrderRequest, from: OrderFrom): Promise<MoveOutcome> {
  noteSubmit(req.clientId, { venue: order.venue, market: { venue: order.venue, symbol: req.symbol }, side: req.side, ...preTrade(order.venue, req) });
  const outcome = await source.moveOrder(order.venue, order.venueOrderId, order.size, req, from);
  if (outcome.result) record(outcome.result);
  return outcome;
}

/** A filled result (order or spot swap), joined with its note by `clientId`. */
export function record(result: OrderAnswer): void {
  const note = pending.get(result.clientId);
  if (!note || result.filledSize <= 0) return;
  pending.delete(result.clientId);
  add(note, result, Date.now());
}

/** SOL is money too, unless USDC is on the other side: then it is what was traded. */
export const swapSide = (q: SpotQuote): { side: OrderSide; mint: string } =>
  q.inMint === USDC_MINT || (q.inMint === SOL_MINT && q.outMint !== USDC_MINT) ? { side: "buy", mint: q.outMint } : { side: "sell", mint: q.inMint };

/** A swap found landed later, maybe after a restart, so without its submit note. False if it is already here. */
export function recordSwap({ quote, sentAt, result }: SwapCheck, wallet: string): boolean {
  if (!result || useJournal.getState().entries.some((e) => e.id === result.clientId)) return false;
  const { side, mint } = swapSide(quote);
  pending.delete(result.clientId);
  add({ venue: "solana", market: { venue: "solana", symbol: mint }, side, preMark: quote.refPx, quote, wallet }, result, sentAt);
  return true;
}

function add(note: SubmitNote & Pick<JournalEntry, "wallet">, result: OrderAnswer, at: number) {
  const entry: JournalEntry = {
    ...note,
    id: result.clientId,
    at,
    size: result.filledSize,
    fillPx: result.avgPrice ?? note.quote?.refPx ?? 0,
    // 0 = unknown: entryFee reads it from the venue fills; spot swaps carry their network + priority fee
    fee: result.feeUsd ?? 0,
    orderId: result.venueOrderId ?? undefined,
    latencyMs: result.latencyMs ?? undefined,
    txSig: result.txSignature ?? undefined,
  };
  useJournal.setState((s) => ({ entries: [...s.entries, entry] }));
}

/** What rounding may leave uncovered, as a share of the sell. */
const DUST = 1e-6;

/**
 * Realized USD PnL per spot sell, FIFO per mint, after both sides' fees. Null when some of what was
 * sold wasn't bought in Desk: its cost is unknown, so there is no honest number.
 */
export function spotPnl(entries: JournalEntry[]): Map<string, number | null> {
  const lots = new Map<string, { size: number; px: number }[]>();
  const pnl = new Map<string, number | null>();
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
    pnl.set(e.id, left > e.size * DUST ? null : realized);
  }
  return pnl;
}

/** Spot PnL of sells since `since` (unix ms), and how many had an unknown cost and are left out. */
export function spotSince(entries: JournalEntry[], since: number): { usd: number; unknown: number } {
  const pnl = spotPnl(entries);
  const sells = entries.filter((e) => e.at >= since && pnl.has(e.id)).map((e) => pnl.get(e.id)!);
  return { usd: sells.reduce((s, p) => s + (p ?? 0), 0), unknown: sells.filter((p) => p === null).length };
}

const isFillOf = (f: Fill, e: JournalEntry) =>
  f.venue === e.venue && ((e.txSig !== undefined && f.txSig === e.txSig) || (e.orderId !== undefined && f.orderId === e.orderId));

/** What the venue charged for a recorded order. Undefined unless its fills add up to the recorded size. */
export function entryFee(e: JournalEntry, fills: Fill[]): number | undefined {
  if (e.fee) return e.fee;
  const own = fills.filter((f) => isFillOf(f, e));
  const size = own.reduce((s, f) => s + f.size, 0);
  return own.length > 0 && Math.abs(size - e.size) <= e.size * 1e-6 ? own.reduce((s, f) => s + f.feeUsd, 0) : undefined;
}

/**
 * True when the venue's fills are the full word on this entry, so an entry without a match is not
 * a trade of this account. Not so while the venue hasn't answered, for trades older than a full
 * page, and where signatures prove the fill is missing (indexer still behind).
 */
function venueWouldHaveIt(e: JournalEntry, fills: Fill[], loaded: readonly Venue[]): boolean {
  if (!loaded.includes(e.venue)) return false;
  const own = fills.filter((f) => f.venue === e.venue);
  if (e.txSig && own.every((f) => f.txSig)) return false;
  const isFullPage = own.length >= (FILL_LIMIT[e.venue] ?? Infinity);
  return !isFullPage || own.some((f) => f.at <= e.at);
}

/** Venue fills plus the recorded ones they don't cover, newest first. `loaded`: venues whose fills are in `fills`. */
export function journalRows(fills: Fill[], entries: JournalEntry[], loaded: readonly Venue[]): JournalRow[] {
  const spot = spotPnl(entries);
  // the first fill of a recorded order takes over its key, and with it the notes written on it
  const keys = new Map<Fill, string>();
  const uncovered = entries.filter((e) => {
    const fill = fills.find((f) => isFillOf(f, e));
    if (fill) keys.set(fill, e.id);
    return !fill && !venueWouldHaveIt(e, fills, loaded);
  });
  const fromFills = fills.map((f) => ({
    key: keys.get(f) ?? `${f.venue}:${f.id}`, id: f.id, txSig: f.txSig, at: f.at, venue: f.venue, symbol: f.symbol, side: f.side, size: f.size, px: f.price, fee: f.feeUsd, pnl: f.pnlUsd,
  }));
  const fromEntries = uncovered.map((e) => ({
    key: e.id, id: e.orderId ?? e.id, txSig: e.txSig, at: e.at, venue: e.venue, symbol: e.market.symbol, side: e.side, size: e.size, px: e.fillPx, fee: e.fee || undefined, pnl: spot.get(e.id),
  }));
  return [...fromFills, ...fromEntries].sort((a, b) => b.at - a.at);
}
