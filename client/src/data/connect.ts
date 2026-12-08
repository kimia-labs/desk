import { useEffect } from "react";
import type { Candle, Desk, Market, StreamEvent, Sub, Venue, VenueAccount } from "@/model";
import { initSource, source, type DataSourceKind } from "@/data/source";
import { setWallet, useAccount } from "@/store/account";
import { STALE_AFTER_MS, TRADES_KEPT, VENUES, useMarket, type Feed } from "@/store/market";

// Starts the active DataSource and pipes its stream into the stores.

const FLUSH_MS = 50;
const NEWS_POLL_MS = 30_000;
const SUBS_DEBOUNCE_MS = 100;
/** feed.updatedAt only needs ~1s resolution (staleness is 10s); avoids a re-render per tick */
const FEED_TOUCH_MS = 1000;

const venueOf = (marketId: string) => marketId.split(":")[0] as Venue;

// ---- event routing (batched: one store write per flush, not per event) ----

let queue: StreamEvent[] = [];
let flushTimer: ReturnType<typeof setTimeout> | undefined;

function enqueue(e: StreamEvent) {
  // candles go straight to the chart; they never touch the store
  if (e.type === "candle") return emitCandle(e.data.marketId, e.data.interval, e.data.candle);
  queue.push(e);
  flushTimer ??= setTimeout(flush, FLUSH_MS);
}

function flush() {
  flushTimer = undefined;
  const events = queue;
  queue = [];
  const now = Date.now();
  const m = useMarket.getState();
  const tickers = { ...m.tickers };
  const books = { ...m.books };
  const trades = { ...m.trades };
  const liquidations = { ...m.liquidations };
  let feeds = m.feeds;
  let desk = useAccount.getState().desk;

  const touch = (venue: Venue, patch: Partial<Feed>) => {
    const f = feeds[venue];
    if (!f) return;
    feeds = { ...feeds, [venue]: { ...f, ...patch } };
  };

  /** data arrived from `venue`: live, and fresh for the staleness check */
  const heard = (venue: Venue) => {
    const f = feeds[venue];
    if (f && f.status !== "error" && (f.status === "loading" || now - f.updatedAt > FEED_TOUCH_MS)) touch(venue, { status: "live", updatedAt: now });
  };

  for (const e of events) {
    if (e.type === "ticker") {
      tickers[e.data.marketId] = e.data;
      heard(venueOf(e.data.marketId));
    } else if (e.type === "book") {
      books[e.data.marketId] = e.data.book;
    } else if (e.type === "trades") {
      const { marketId, trades: fresh } = e.data;
      const newest = [...fresh].reverse();
      trades[marketId] = [...newest, ...(trades[marketId] ?? [])].slice(0, TRADES_KEPT);
      const liqs = newest.filter((t) => t.liquidation);
      if (liqs.length) liquidations[marketId] = [...liqs, ...(liquidations[marketId] ?? [])].slice(0, TRADES_KEPT);
      heard(venueOf(marketId));
    } else if (e.type === "status") {
      if (e.data.status === "disconnected") touch(e.data.venue, { status: "error" });
      else if (e.data.status === "ok") touch(e.data.venue, { status: "live", updatedAt: now });
      else if (e.data.status === "stale") {
        // age feed past cutoff so it reads stale now; needs_key is wallet state, desk carries it
        const f = feeds[e.data.venue];
        if (f?.status === "live") touch(e.data.venue, { updatedAt: Math.min(f.updatedAt, now - STALE_AFTER_MS - 1) });
      }
    } else if (e.type === "desk") {
      desk = e.data;
    } else if (e.type === "account") {
      desk = withAccount(desk, e.data);
      heard(e.data.venue);
    }
  }

  useMarket.setState({ tickers, books, trades, liquidations, feeds });
  // a desk arriving after the wallet was removed is stale
  if (desk !== useAccount.getState().desk && useAccount.getState().wallet.kind !== "none") useAccount.setState({ desk });
}

function withAccount(desk: Desk | null, account: VenueAccount): Desk {
  const venues = [...(desk?.venues.filter((v) => v.venue !== account.venue) ?? []), account].sort(
    (a, b) => VENUES.indexOf(a.venue) - VENUES.indexOf(b.venue),
  );
  return {
    totalEquityUsd: venues.reduce((s, v) => s + v.equityUsd, 0),
    uPnl: venues.reduce((s, v) => s + v.uPnl, 0),
    venues,
  };
}

// ---- candle bus (chart) ----

type CandleListener = (candle: Candle) => void;
const candleListeners = new Map<string, Set<CandleListener>>();
const candleKey = (marketId: string, interval: string) => `${marketId}|${interval}`;

function emitCandle(marketId: string, interval: string, candle: Candle) {
  candleListeners.get(candleKey(marketId, interval))?.forEach((l) => l(candle));
}

export function onCandle(marketId: string, interval: string, listener: CandleListener) {
  const key = candleKey(marketId, interval);
  const set = candleListeners.get(key) ?? new Set();
  set.add(listener);
  candleListeners.set(key, set);
  return () => set.delete(listener);
}

// ---- subscriptions (ref-counted across widgets) ----

const subCounts = new Map<string, number>();
let subsTimer: ReturnType<typeof setTimeout> | undefined;

function pushSubs() {
  clearTimeout(subsTimer);
  subsTimer = setTimeout(() => source?.setSubs([...subCounts.keys()].map((k) => JSON.parse(k) as Sub)), SUBS_DEBOUNCE_MS);
}

/** Declare the streams a widget needs; the full set is sent to the source (debounced). */
export function useSubs(subs: Sub[]) {
  const key = JSON.stringify(subs);
  useEffect(() => {
    const keys = (JSON.parse(key) as Sub[]).map((s) => JSON.stringify(s));
    keys.forEach((k) => subCounts.set(k, (subCounts.get(k) ?? 0) + 1));
    pushSubs();
    return () => {
      keys.forEach((k) => {
        const n = (subCounts.get(k) ?? 1) - 1;
        if (n > 0) subCounts.set(k, n);
        else subCounts.delete(k);
      });
      pushSubs();
    };
  }, [key]);
}

export const tickerSub = (m: Market): Sub => ({ type: "ticker", venue: m.venue, symbol: m.symbol });

/** Widget "Retry" on a broken feed: mock reconnects; Rust gets the subs again. */
export function retryVenue(venue: Venue) {
  if (source.dev) source.dev.setVenue(venue, "live");
  else pushSubs();
}

// ---- lifecycle ----

/** Boots the source; returns stop. App runs it in an effect (hot reload / StrictMode safe). */
let generation = 0;

export async function startData(kind: DataSourceKind): Promise<() => void> {
  const gen = ++generation;
  const src = await initSource(kind);
  // a newer start overtook this one (StrictMode / hot reload); opening now would replace its stream
  if (gen !== generation) return () => {};
  const close = src.openStream(enqueue);
  pushSubs();

  const load = async () => {
    const [markets, events, tickerSets, wallet] = await Promise.all([
      Promise.all(VENUES.map((v) => src.markets(v).catch(() => []))).then((r) => r.flat()),
      src.events().catch(() => []),
      // null = venue unreachable → feed error; a snapshot = venue live even if nothing streams for it yet
      Promise.all(VENUES.map((v) => src.tickers(v).catch(() => null))),
      src.walletStatus().catch(() => ({ kind: "none" }) as const),
    ]);
    setWallet(wallet);
    const now = Date.now();
    useMarket.setState((s) => ({
      markets,
      events,
      tickers: { ...Object.fromEntries(tickerSets.flatMap((t) => t ?? []).map((t) => [t.marketId, t])), ...s.tickers },
      feeds: Object.fromEntries(
        VENUES.map((v, i) => [v, s.feeds[v].status !== "loading" ? s.feeds[v] : { status: tickerSets[i] ? "live" : "error", updatedAt: now }]),
      ) as typeof s.feeds,
      ready: true,
    }));
  };
  const loadNews = () =>
    src
      .news()
      .then((news) => useMarket.setState({ news }))
      .catch(() => {});

  void load();
  void loadNews();
  const newsTimer = setInterval(loadNews, NEWS_POLL_MS);
  return () => {
    close();
    clearInterval(newsTimer);
    clearTimeout(flushTimer);
    flushTimer = undefined;
    queue = [];
  };
}
