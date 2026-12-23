import { useEffect } from "react";
import type { Candle, Desk, LaunchEvent, Market, StreamEvent, Sub, Venue, VenueAccount } from "@/model";
import { initSource, source, type DataSourceKind } from "@/data/source";
import { refreshWalletBalances, refreshWalletTokens, setWallet, useAccount } from "@/store/account";
import { LAUNCHES_KEPT, STALE_AFTER_MS, TRADES_KEPT, VENUES, marketById, putSpotMarket, useMarket, type Feed } from "@/store/market";
import { putPair } from "@/store/pairs";

// Starts the active DataSource and pipes its stream into the stores.

const FLUSH_MS = 50;
const NEWS_POLL_MS = 30_000;
/** Wallet SOL/USDC: one RPC call each; fund moves refresh it immediately too. */
const WALLET_POLL_MS = 30_000;
/** The rest of the wallet: a few calls each. */
const TOKENS_POLL_MS = 60_000;
const SUBS_DEBOUNCE_MS = 100;
/** feed.updatedAt only needs ~1s resolution (staleness is 10s); avoids a re-render per tick */
const FEED_TOUCH_MS = 1000;
/** startup snapshot: give up on a hung attempt after this, then retry with backoff */
const LOAD_TIMEOUT_MS = 20_000;
const LOAD_RETRY_MIN_MS = 2_000;
const LOAD_RETRY_MAX_MS = 30_000;
/** No stream message for this long while widgets hold subs → the Channel is stuck: reopen it */
const STREAM_SILENT_MS = 15_000;
const WATCHDOG_EVERY_MS = 5_000;

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

const venueOf = (marketId: string) => marketId.split(":")[0] as Venue;

// ---- event routing (batched: one store write per flush, not per event) ----

/** Events of one key replace each other in the queue; unkeyed ones (status) all stay. */
function coalesceKey(e: StreamEvent): string | undefined {
  switch (e.type) {
    case "ticker":
      return `ticker|${e.data.marketId}`;
    case "book":
      return `book|${e.data.marketId}`;
    case "trades":
      return `trades|${e.data.marketId}`;
    case "account":
      return `account|${e.data.venue}`;
    case "desk":
      return "desk";
    case "pool_stats":
      return `pool_stats|${e.data.pool}`;
    case "launch":
      return `launch|${e.data.kind}|${e.data.mint}`;
    default:
      return undefined;
  }
}

function coalesce(older: StreamEvent, newer: StreamEvent): StreamEvent {
  if (older.type !== "trades" || newer.type !== "trades") return newer;
  return { ...newer, data: { ...newer.data, trades: [...older.data.trades, ...newer.data.trades].slice(-TRADES_KEPT) } };
}

/** Pending events, bounded however late the flush (hidden windows throttle timers): snapshots latest-wins,
 * trades merge per market, launches dedupe. Replaced keys move to the end (Map order), keeping causal order. */
export function createEventQueue() {
  let pending = new Map<string, StreamEvent>();
  let seq = 0;
  return {
    push(e: StreamEvent) {
      const key = coalesceKey(e) ?? `#${seq++}`;
      const older = pending.get(key);
      pending.delete(key);
      pending.set(key, older ? coalesce(older, e) : e);
    },
    drain(): StreamEvent[] {
      const events = [...pending.values()];
      pending = new Map();
      return events;
    },
    get size() {
      return pending.size;
    },
  };
}

/** Watchdog: the stream went quiet although widgets are waiting on data. */
export const streamStalled = (now: number, lastMessageAt: number, expectingData: boolean) =>
  expectingData && now - lastMessageAt > STREAM_SILENT_MS;

const queue = createEventQueue();
let flushTimer: ReturnType<typeof setTimeout> | undefined;
/** Desk that arrived before the wallet was known; applied once load() sets the wallet. */
let heldDesk: Desk | null = null;

export function enqueue(e: StreamEvent) {
  // candles go straight to the chart; they never touch the store
  if (e.type === "candle") return emitCandle(e.data.marketId, e.data.interval, e.data.candle);
  if (e.type === "pair") return putPair(e.data);
  queue.push(e);
  flushTimer ??= setTimeout(flush, FLUSH_MS);
}

function applyDesk(desk: Desk | null) {
  const { wallet, walletLoaded, desk: current } = useAccount.getState();
  if (!walletLoaded) {
    heldDesk = desk;
    return;
  }
  heldDesk = null;
  // a desk arriving after the wallet was removed is stale
  if (desk !== current && wallet.kind !== "none") useAccount.setState({ desk });
}

const releaseHeldDesk = () => heldDesk && applyDesk(heldDesk);

function flush() {
  flushTimer = undefined;
  const events = queue.drain();
  const now = Date.now();
  const m = useMarket.getState();
  // copied only when this flush holds such events: an unchanged map keeps its identity, so its readers don't re-run
  const has = (type: StreamEvent["type"]) => events.some((e) => e.type === type);
  const tickers = has("ticker") ? { ...m.tickers } : m.tickers;
  const books = has("book") ? { ...m.books } : m.books;
  const trades = has("trades") ? { ...m.trades } : m.trades;
  const poolStats = has("pool_stats") ? { ...m.poolStats } : m.poolStats;
  let liquidations = m.liquidations;
  const launched: LaunchEvent[] = [];
  let feeds = m.feeds;
  let desk = heldDesk ?? useAccount.getState().desk;

  const touch = (venue: Venue, patch: Partial<Feed>) => {
    const f = feeds[venue];
    if (!f) return;
    feeds = { ...feeds, [venue]: { ...f, ...patch } };
  };

  /** data arrived from `venue`: live, and fresh for the staleness check. Market data proves a
   *  reconnect (`revive`); venues don't always send status "ok" after one. */
  const heard = (venue: Venue, revive = false) => {
    const f = feeds[venue];
    if (!f || (f.status === "error" && !revive)) return;
    if (f.status !== "live" || now - f.updatedAt > FEED_TOUCH_MS) touch(venue, { status: "live", updatedAt: now });
  };

  for (const e of events) {
    if (e.type === "ticker") {
      tickers[e.data.marketId] = e.data;
      heard(venueOf(e.data.marketId), true);
    } else if (e.type === "book") {
      books[e.data.marketId] = e.data.book;
    } else if (e.type === "trades") {
      const { marketId, trades: fresh } = e.data;
      const newest = [...fresh].reverse();
      trades[marketId] = [...newest, ...(trades[marketId] ?? [])].slice(0, TRADES_KEPT);
      const liqs = newest.filter((t) => t.liquidation);
      if (liqs.length) liquidations = { ...liquidations, [marketId]: [...liqs, ...(liquidations[marketId] ?? [])].slice(0, TRADES_KEPT) };
      heard(venueOf(marketId), true);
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
    } else if (e.type === "pool_stats") {
      poolStats[e.data.pool] = e.data;
    } else if (e.type === "launch") {
      launched.unshift(e.data);
    }
  }

  const launches = launched.length ? [...launched, ...m.launches].slice(0, LAUNCHES_KEPT) : m.launches;
  useMarket.setState({ tickers, books, trades, liquidations, feeds, poolStats, launches });
  applyDesk(desk);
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

const spotLoads = new Map<string, Promise<Market>>();

/** Spot token by mint into the store; tokenOverview also lists it on the server. One request per mint in flight. */
export function loadSpot(mint: string): Promise<Market> {
  const known = marketById(`solana:${mint}`);
  if (known) return Promise.resolve(known);
  let load = spotLoads.get(mint);
  if (!load) {
    load = source
      .tokenOverview(mint)
      .then(({ market }) => {
        putSpotMarket(market);
        // solana has no startup snapshot: its first answer is what makes the feed live
        useMarket.setState((s) => (s.feeds.solana.status === "live" ? s : { feeds: { ...s.feeds, solana: { status: "live", updatedAt: Date.now() } } }));
        return market;
      })
      .finally(() => spotLoads.delete(mint));
    spotLoads.set(mint, load);
  }
  return load;
}

/** Widget "Retry" on a broken feed: the source drops the venue's connection and reconnects. */
export function retryVenue(venue: Venue) {
  source.reconnect(venue).catch((e) => console.error("reconnect failed", e));
}

// ---- lifecycle ----

/** Boots the source; returns stop. App runs it in an effect (hot reload / StrictMode safe). */
let generation = 0;

export async function startData(kind: DataSourceKind, serverUrl?: string): Promise<() => void> {
  const gen = ++generation;
  const src = await initSource(kind, serverUrl);
  // a newer start overtook this one (StrictMode / hot reload); opening now would replace its stream
  if (gen !== generation) return () => {};
  let lastMessageAt = Date.now();
  const onEvent = (e: StreamEvent) => {
    lastMessageAt = Date.now();
    enqueue(e);
  };
  let close = src.openStream(onEvent);
  pushSubs();
  // One lost Channel message stalls every later one (delivery is in order): reopen.
  const watchdog = setInterval(() => {
    if (!streamStalled(Date.now(), lastMessageAt, subCounts.size > 0)) return;
    console.warn("stream silent; reopening");
    close();
    close = src.openStream(onEvent);
    pushSubs();
    lastMessageAt = Date.now();
  }, WATCHDOG_EVERY_MS);

  /** Snapshot load. Returns false when a venue failed, so the caller retries. */
  const load = async (): Promise<boolean> => {
    const [markets, events, tickerSets, wallet] = await Promise.all([
      Promise.all(VENUES.map((v) => src.markets(v).catch(() => []))).then((r) => r.flat()),
      src.events().catch(() => []),
      // null = venue unreachable → feed error; a snapshot = venue live even if nothing streams for it yet
      Promise.all(VENUES.map((v) => src.tickers(v).catch(() => null))),
      // null = status unknown: never treat as "no wallet", or the UI offers to create a new one
      src.walletStatus().catch(() => null),
    ]);
    if (stopped) return true;
    if (wallet) {
      setWallet(wallet);
      releaseHeldDesk();
    }
    const now = Date.now();
    useMarket.setState((s) => ({
      // the snapshot covers trading venues only: spot tokens and the solana feed stay as they are
      markets: markets.length ? [...markets, ...s.markets.filter((m) => m.venue === "solana")] : s.markets,
      events: events.length ? events : s.events,
      tickers: { ...Object.fromEntries(tickerSets.flatMap((t) => t ?? []).map((t) => [t.marketId, t])), ...s.tickers },
      feeds: {
        ...s.feeds,
        ...Object.fromEntries(
          VENUES.map((v, i) => [v, s.feeds[v].status === "live" ? s.feeds[v] : { status: tickerSets[i] ? "live" : "error", updatedAt: now }]),
        ),
      },
      ready: true,
    }));
    return markets.length > 0 && tickerSets.every(Boolean) && wallet !== null;
  };

  // Retry until every venue answered: a dev reload can drop in-flight IPC replies (the promises
  // then never settle, hence the timeout), and the app may start offline.
  let stopped = false;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  const loadUntilComplete = async (delay = LOAD_RETRY_MIN_MS) => {
    const complete = await Promise.race([load(), sleep(LOAD_TIMEOUT_MS).then(() => false)]);
    if (complete || stopped) return;
    retryTimer = setTimeout(() => void loadUntilComplete(Math.min(delay * 2, LOAD_RETRY_MAX_MS)), delay);
  };
  const loadNews = () =>
    src
      .news()
      .then((news) => useMarket.setState({ news }))
      .catch(() => {});

  void loadUntilComplete();
  void loadNews();
  const newsTimer = setInterval(loadNews, NEWS_POLL_MS);
  const walletTimer = setInterval(() => void refreshWalletBalances(), WALLET_POLL_MS);
  const tokensTimer = setInterval(() => void refreshWalletTokens(), TOKENS_POLL_MS);
  return () => {
    stopped = true;
    clearInterval(walletTimer);
    clearInterval(tokensTimer);
    clearTimeout(retryTimer);
    clearInterval(watchdog);
    close();
    clearInterval(newsTimer);
    clearTimeout(flushTimer);
    flushTimer = undefined;
    queue.drain();
    heldDesk = null;
  };
}
