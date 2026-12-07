import { create } from "zustand";
import type { Book, Market, MarketRef, NewsItem, PredictionEvent, Ticker, Trade, Venue } from "@/model";

// Cache of market data, filled only by data/connect.ts from the active DataSource.

export type FeedStatus = "loading" | "live" | "error";
export type Feed = { status: FeedStatus; updatedAt: number };

export const STALE_AFTER_MS = 10_000;
export const VENUES: Venue[] = ["pacifica", "phoenix", "jupiter_predict"];
/** prints kept per market (newest first) */
export const TRADES_KEPT = 200;

type MarketStore = {
  /** markets + events loaded */
  ready: boolean;
  markets: Market[];
  events: PredictionEvent[];
  tickers: Record<string, Ticker>;
  /** keyed by marketId; merged books by "merged:{symbol}" */
  books: Record<string, Book>;
  /** keyed by marketId, newest first; liquidations kept apart so busy tapes don't evict them */
  trades: Record<string, Trade[]>;
  liquidations: Record<string, Trade[]>;
  news: NewsItem[];
  feeds: Record<Venue, Feed>;
};

const initialFeed = (): Feed => ({ status: "loading", updatedAt: 0 });

export const useMarket = create<MarketStore>()(() => ({
  ready: false,
  markets: [],
  events: [],
  tickers: {},
  books: {},
  trades: {},
  liquidations: {},
  news: [],
  feeds: { pacifica: initialFeed(), phoenix: initialFeed(), jupiter_predict: initialFeed() },
}));

/** Markets a ref can point at: one market, or every venue's perp for the coin when merged. */
export function resolveMarkets(ref: MarketRef): Market[] {
  const { markets } = useMarket.getState();
  if (ref.venue === "merged") return markets.filter((m) => m.kind === "perp" && m.symbol === ref.symbol);
  const exact = markets.find((m) => m.venue === ref.venue && m.symbol === ref.symbol);
  return exact ? [exact] : [];
}

export function findMarket(ref: MarketRef): Market | undefined {
  return resolveMarkets(ref)[0];
}

export function marketById(id: string): Market | undefined {
  return useMarket.getState().markets.find((m) => m.id === id);
}

/** "SOL-PERP", "SOL · Merged", or the prediction question. */
export function marketLabel(ref: MarketRef): string {
  if (ref.venue === "merged") return `${ref.symbol} · Merged`;
  return findMarket(ref)?.name ?? ref.symbol;
}
