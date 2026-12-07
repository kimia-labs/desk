import type { Book, Level, Market, Ticker, Venue } from "@/model";
import { BREAKING_HEADLINES, MARKETS, NEWS_SEED, seedPrice } from "@/mock/catalog";
import { useMarket } from "@/store/market";

// Simulated venue streams (stand-in for Rust Tauri Channels).
const TICK_MS = 1000;
const FIRST_DATA_MS = 900;
const NEWS_EVERY_TICKS = 45;
const BOOK_LEVELS = 50;

function randomWalk(price: number, market: Market) {
  const vol = market.kind === "prediction" ? 0.006 : 0.0009;
  const next = price * (1 + (Math.random() - 0.5) * 2 * vol);
  if (market.kind === "prediction") return Math.min(0.99, Math.max(0.01, next));
  return Math.round(next / market.tick) * market.tick;
}

function initialTicker(market: Market): Ticker {
  const last = seedPrice(market);
  const isPerp = market.kind === "perp";
  return {
    marketId: market.id,
    last,
    change24h: (Math.random() - 0.4) * (isPerp ? 0.06 : 0.12),
    // Pacifica/Phoenix send no 24h high/low (crates/model); OI is perps-only
    high24h: isPerp ? undefined : last * 1.021,
    low24h: isPerp ? undefined : last * 0.976,
    volume24h: isPerp ? last * 1_000_000 * (1 + Math.random()) : 250_000 + Math.random() * 2_000_000,
    openInterestUsd: isPerp ? last * 400_000 * (1 + Math.random()) : undefined,
    fundingLong: isPerp ? 0.0000125 : undefined,
    fundingShort: isPerp ? -0.0000125 : undefined,
    updatedAt: Date.now(),
  };
}

function nextTicker(prev: Ticker, market: Market): Ticker {
  const last = randomWalk(prev.last, market);
  const open = prev.last / (1 + prev.change24h);
  return {
    ...prev,
    last,
    change24h: last / open - 1,
    high24h: prev.high24h === undefined ? undefined : Math.max(prev.high24h, last),
    low24h: prev.low24h === undefined ? undefined : Math.min(prev.low24h, last),
    volume24h: prev.volume24h + Math.random() * prev.volume24h * 0.0005,
    fundingLong: prev.fundingLong !== undefined ? prev.fundingLong + (Math.random() - 0.5) * 1e-6 : undefined,
    fundingShort: prev.fundingShort !== undefined ? -(prev.fundingLong ?? 0) : undefined,
    updatedAt: Date.now(),
  };
}

function buildBook(market: Market, mid: number): Book {
  const step = market.kind === "prediction" ? 0.01 : market.tick * Math.max(1, Math.round((mid * 0.0001) / market.tick));
  const level = (i: number, isAsk: boolean): Level => {
    const raw = isAsk ? mid + step * (i + 1) : mid - step * (i + 1);
    const price = market.kind === "prediction" ? Math.round(raw * 100) / 100 : Math.round(raw / market.tick) * market.tick;
    const baseSize = market.kind === "prediction" ? 400 : 5000 / mid;
    return { price, size: baseSize * (0.3 + Math.random() * 2) * (1 + i * 0.08), venue: market.venue };
  };
  const levels = Array.from({ length: BOOK_LEVELS }, (_, i) => i);
  return {
    asks: levels.map((i) => level(i, true)).filter((l) => market.kind !== "prediction" || l.price < 1),
    bids: levels.map((i) => level(i, false)).filter((l) => l.price > 0),
    updatedAt: Date.now(),
  };
}

function isVenueLive(venue: Venue) {
  const feed = useMarket.getState().feeds[venue];
  return feed.status === "live" && !feed.frozen;
}

function tick(count: number) {
  const { tickers, books } = useMarket.getState();
  const nextTickers = { ...tickers };
  const nextBooks = { ...books };
  for (const market of MARKETS) {
    if (!isVenueLive(market.venue)) continue;
    const ticker = nextTicker(tickers[market.id] ?? initialTicker(market), market);
    nextTickers[market.id] = ticker;
    nextBooks[market.id] = buildBook(market, ticker.last);
  }
  useMarket.setState({ tickers: nextTickers, books: nextBooks });

  const now = Date.now();
  for (const venue of ["pacifica", "phoenix", "jupiter_predict"] as Venue[]) {
    if (isVenueLive(venue)) useMarket.getState().setFeed(venue, { updatedAt: now });
  }

  if (count % NEWS_EVERY_TICKS === 0) {
    const pick = BREAKING_HEADLINES[Math.floor(Math.random() * BREAKING_HEADLINES.length)];
    useMarket.setState((s) => ({ news: [{ ...pick, id: `live-${now}`, publishedAt: now }, ...s.news] }));
  }
}

/** Retry after a simulated error: brief loading, then live again. */
export function reconnectVenue(venue: Venue) {
  const { setFeed } = useMarket.getState();
  setFeed(venue, { status: "loading", frozen: false });
  setTimeout(() => setFeed(venue, { status: "live", updatedAt: Date.now() }), FIRST_DATA_MS);
}

/** Starts the feed; returns stop(). App runs it in an effect so hot reload / StrictMode restart it cleanly. */
export function startMockFeed(): () => void {
  let interval: ReturnType<typeof setInterval> | undefined;
  const boot = setTimeout(() => {
    const now = Date.now();
    useMarket.setState({
      tickers: Object.fromEntries(MARKETS.map((m) => [m.id, initialTicker(m)])),
      books: Object.fromEntries(MARKETS.map((m) => [m.id, buildBook(m, seedPrice(m))])),
      news: NEWS_SEED,
      feeds: {
        pacifica: { status: "live", updatedAt: now, frozen: false },
        phoenix: { status: "live", updatedAt: now, frozen: false },
        jupiter_predict: { status: "live", updatedAt: now, frozen: false },
      },
    });
    let count = 1;
    interval = setInterval(() => tick(count++), TICK_MS);
  }, FIRST_DATA_MS);
  return () => {
    clearTimeout(boot);
    clearInterval(interval);
  };
}
