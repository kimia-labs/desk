import type { Book, Level, Venue } from "@/model";

/** One price level; merged books sum every venue quoting it. `venue` = largest contributor (ticket target). */
export type BookLevel = Level & { venues: Venue[] };
export type Row = BookLevel & { total: number };

const BUCKET_EPSILON = 1e-9;

/** Buckets levels to `step` across venues. Bids round down, asks up; sorted best first. */
export function groupLevels(levels: Level[], step: number, isAsk: boolean): BookLevel[] {
  const buckets = new Map<number, { size: number; byVenue: Map<Venue, number> }>();
  for (const l of levels) {
    const n = isAsk ? Math.ceil(l.price / step - BUCKET_EPSILON) : Math.floor(l.price / step + BUCKET_EPSILON);
    const bucket = buckets.get(n) ?? { size: 0, byVenue: new Map() };
    bucket.size += l.size;
    bucket.byVenue.set(l.venue, (bucket.byVenue.get(l.venue) ?? 0) + l.size);
    buckets.set(n, bucket);
  }
  return [...buckets.entries()]
    .map(([n, b]) => toLevel(n * step, b.size, b.byVenue))
    .sort((a, b) => (isAsk ? a.price - b.price : b.price - a.price));
}

function toLevel(price: number, size: number, byVenue: Map<Venue, number>): BookLevel {
  const venues = [...byVenue.entries()].sort((a, b) => b[1] - a[1]).map(([v]) => v);
  return { price, size, venue: venues[0], venues };
}

export function withTotals(levels: BookLevel[]): Row[] {
  let total = 0;
  return levels.map((l) => ({ ...l, total: (total += l.size) }));
}

/** Sizes in quote currency (USDC): base size × price per level. */
export const inQuote = (levels: BookLevel[]): BookLevel[] => levels.map((l) => ({ ...l, size: l.size * l.price }));

export const last =<T,>(rows: T[]): T | undefined => rows[rows.length - 1];

/** No book of a binary market: No bids = 1 − Yes asks, No asks = 1 − Yes bids. */
export function mirrorBook(yes: Pick<Book, "bids" | "asks">): Pick<Book, "bids" | "asks"> {
  const flip = (l: Level): Level => ({ ...l, price: 1 - l.price });
  return { bids: yes.asks.map(flip), asks: yes.bids.map(flip) };
}
