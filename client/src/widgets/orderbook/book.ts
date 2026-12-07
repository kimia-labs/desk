import type { Book, Level } from "@/model";

export type Row = Level & { total: number };

/** Buckets levels to `step`, per venue (merged books keep one row per venue). Bids round down, asks up. */
export function groupLevels(levels: Level[], step: number, isAsk: boolean): Level[] {
  const buckets = new Map<string, Level>();
  for (const l of levels) {
    const n = isAsk ? Math.ceil(l.price / step - 1e-9) : Math.floor(l.price / step + 1e-9);
    const key = `${n}:${l.venue}`;
    const bucket = buckets.get(key);
    if (bucket) bucket.size += l.size;
    else buckets.set(key, { price: n * step, size: l.size, venue: l.venue });
  }
  return [...buckets.values()].sort((a, b) => (isAsk ? a.price - b.price : b.price - a.price));
}

export function withTotals(levels: Level[]): Row[] {
  let total = 0;
  return levels.map((l) => ({ ...l, total: (total += l.size) }));
}

export const last = <T,>(rows: T[]): T | undefined => rows[rows.length - 1];

/** No book of a binary market: No bids = 1 − Yes asks, No asks = 1 − Yes bids. */
export function mirrorBook(yes: Pick<Book, "bids" | "asks">): Pick<Book, "bids" | "asks"> {
  const flip = (l: Level): Level => ({ ...l, price: 1 - l.price });
  return { bids: yes.asks.map(flip), asks: yes.bids.map(flip) };
}
