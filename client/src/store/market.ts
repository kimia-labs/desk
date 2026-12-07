import { create } from "zustand";
import type { Book, Market, MarketRef, NewsItem, Ticker, Venue } from "@/model";
import { MARKETS } from "@/mock/catalog";

export type FeedStatus = "loading" | "live" | "error";
export type Feed = { status: FeedStatus; updatedAt: number; frozen: boolean };

export const STALE_AFTER_MS = 10_000;

type MarketStore = {
  tickers: Record<string, Ticker>;
  books: Record<string, Book>;
  news: NewsItem[];
  feeds: Record<Venue, Feed>;
  setFeed: (venue: Venue, patch: Partial<Feed>) => void;
};

const initialFeed = (): Feed => ({ status: "loading", updatedAt: 0, frozen: false });

export const useMarket = create<MarketStore>()((set) => ({
  tickers: {},
  books: {},
  news: [],
  feeds: { pacifica: initialFeed(), phoenix: initialFeed(), jupiter_predict: initialFeed() },
  setFeed: (venue, patch) => set((s) => ({ feeds: { ...s.feeds, [venue]: { ...s.feeds[venue], ...patch } } })),
}));

/** Markets a ref can point at: one market, or every venue's market for the coin when merged. */
export function resolveMarkets(ref: MarketRef): Market[] {
  if (ref.venue === "merged") return MARKETS.filter((m) => m.kind === "perp" && m.symbol === ref.symbol);
  const exact = MARKETS.find((m) => m.venue === ref.venue && m.symbol === ref.symbol);
  return exact ? [exact] : [];
}

export function findMarket(ref: MarketRef): Market | undefined {
  return resolveMarkets(ref)[0];
}

/** "SOL-PERP", "SOL · Merged", or the prediction question. */
export function marketLabel(ref: MarketRef): string {
  if (ref.venue === "merged") return `${ref.symbol} · Merged`;
  return findMarket(ref)?.name ?? ref.symbol;
}
