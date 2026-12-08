import type { Level, Market } from "@/model";
import { useSubs } from "@/data/connect";
import { useMarket } from "@/store/market";

/** Subscribes the book and returns raw levels for `markets`' venues (merged: one shared stream per symbol). */
export function useBookLevels(markets: Market[], merged: boolean, depth: number): { bids: Level[]; asks: Level[] } {
  const first = markets[0];
  const bookId = merged ? `merged:${first.symbol}` : first.id;
  useSubs([
    merged
      ? { type: "book", venue: "merged", symbol: first.symbol, depth, venues: markets.map((m) => m.venue) }
      : { type: "book", venue: first.venue, symbol: first.symbol, depth },
  ]);
  const snapshot = useMarket((s) => s.books[bookId]);
  const venues = new Set(markets.map((m) => m.venue));
  return {
    bids: snapshot?.bids.filter((l) => venues.has(l.venue)) ?? [],
    asks: snapshot?.asks.filter((l) => venues.has(l.venue)) ?? [],
  };
}
