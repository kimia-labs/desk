import { create } from "zustand";
import type { Book, LaunchEvent, Market, MarketRef, NewsItem, PoolStats, PredictionEvent, Ticker, Trade, Venue } from "@/model";

// Cache of market data, filled only by data/connect.ts from the active DataSource.

export type FeedStatus = "loading" | "live" | "error";
export type Feed = { status: FeedStatus; updatedAt: number };

export const STALE_AFTER_MS = 10_000;
/** Trading venues: accounts, orders, fills. */
export const VENUES: Venue[] = ["pacifica", "phoenix", "hyperliquid", "jupiter_predict"];
/** Every venue with market data; `solana` spot tokens are data only. */
export const DATA_VENUES: Venue[] = [...VENUES, "solana"];
/** prints kept per market (newest first) */
export const TRADES_KEPT = 200;
export const LAUNCHES_KEPT = 200;

type MarketStore = {
  /** markets + events loaded */
  ready: boolean;
  /** desk-server lost: Pacifica and Phoenix come straight from the venues, token data is off */
  serverDown: boolean;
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
  /** keyed by pool address */
  poolStats: Record<string, PoolStats>;
  /** newest first */
  launches: LaunchEvent[];
};

const initialFeed = (): Feed => ({ status: "loading", updatedAt: 0 });

export const useMarket = create<MarketStore>()(() => ({
  ready: false,
  serverDown: false,
  markets: [],
  events: [],
  tickers: {},
  books: {},
  trades: {},
  liquidations: {},
  news: [],
  poolStats: {},
  launches: [],
  feeds: { pacifica: initialFeed(), phoenix: initialFeed(), hyperliquid: initialFeed(), jupiter_predict: initialFeed(), solana: initialFeed() },
}));

/** Adds or replaces a spot token market (from tokenOverview). */
export function putSpotMarket(market: Market) {
  useMarket.setState((s) => ({ markets: [...s.markets.filter((m) => m.id !== market.id), market] }));
}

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

/**
 * Markets for a picker: with no query, the first `limit` (venue order = venue's own ranking);
 * with a query, the best `limit` matches: exact symbol, symbol prefix, name prefix, then any
 * substring. Keeps venue order within a rank.
 */
export function searchMarkets(markets: Market[], query: string, limit: number): Market[] {
  const q = query.trim().toLowerCase();
  if (!q) return markets.slice(0, limit);
  const rank = (m: Market) => {
    const symbol = m.symbol.toLowerCase();
    const name = m.name.toLowerCase();
    if (symbol === q) return 0;
    if (symbol.startsWith(q)) return 1;
    if (name.startsWith(q)) return 2;
    if (symbol.includes(q) || name.includes(q)) return 3;
    return -1;
  };
  return markets
    .map((m, i) => ({ m, i, r: rank(m) }))
    .filter((x) => x.r >= 0)
    .sort((a, b) => a.r - b.r || a.i - b.i)
    .slice(0, limit)
    .map((x) => x.m);
}

/** A spot market's `symbol` is its mint; this is the ticker people read ("FARTCOIN"). */
export const spotTicker = (m: Market) => m.name.replace(/-SPOT$/, "");

/** "SOL-PERP", "SOL · Merged", or the prediction question. */
export function marketLabel(ref: MarketRef): string {
  if (ref.venue === "merged") return `${ref.symbol} · Merged`;
  return findMarket(ref)?.name ?? ref.symbol;
}
