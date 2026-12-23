import type { BarRange, DataProvider, OHLCV } from "@luxalgo/vela";
import type { Candle } from "@/model";
import { onCandle } from "@/data/connect";
import { source } from "@/data/source";
import { marketById, useMarket } from "@/store/market";
import { barStart, feedOf, foldBars, timeframeMs, withPart } from "./timeframes";

// Vela ↔ DataSource. Vela speaks ms + its timeframe codes; the source speaks unix seconds + intervals.
// Predictions plot as Yes probability 0–100.

export const PROVIDER = "desk";
const DEFAULT_BARS = 500;

/** Vela symbols can't hold a second ":", so the venue separator becomes the first "-". */
export const toSymbol = (marketId: string) => `${PROVIDER}:${marketId.replace(":", "-")}`;
const toMarketId = (ticker: string) => ticker.replace(`${PROVIDER}:`, "").replace("-", ":");

function toBar(c: Candle, scale: number): OHLCV {
  return { time: c.time * 1000, open: c.open * scale, high: c.high * scale, low: c.low * scale, close: c.close * scale, volume: c.volume };
}

const scaleOf = (marketId: string) => (marketById(marketId)?.kind === "prediction" ? 100 : 1);

/** Newest bar getBars returned per chart, so live ticks extend it instead of resetting its open. */
const lastBars = new Map<string, OHLCV>();
/** The small candles inside the newest bar, for a timeframe built from smaller ones. */
const partsOf = new Map<string, OHLCV[]>();
const barKey = (ticker: string, timeframe: string) => `${ticker}|${timeframe}`;

/**
 * Forming bar after a live price tick at `nowMs`. Venues send candles only on trades (some
 * barely at all), so the ticker keeps the last bar moving between them.
 */
export function tickBar(bar: OHLCV | undefined, price: number, nowMs: number, barMs: number): OHLCV {
  const time = barStart(nowMs, barMs);
  if (bar && bar.time === time) return { ...bar, close: price, high: Math.max(bar.high, price), low: Math.min(bar.low, price) };
  const open = bar && bar.time < time ? bar.close : price;
  return { time, open, high: Math.max(open, price), low: Math.min(open, price), close: price, volume: 0 };
}

/** Cap on filler bars per update, so a long sleep can't flood the chart. */
const MAX_FILLERS = 1000;

/** Flat bars (O=H=L=C=prev close, vol 0) for every interval skipped between `prev` and a bar at `time`. */
export function gapFillers(prev: OHLCV | undefined, time: number, barMs: number): OHLCV[] {
  if (!prev) return [];
  const fillers: OHLCV[] = [];
  const c = prev.close;
  for (let t = prev.time + barMs; t < time && fillers.length < MAX_FILLERS; t += barMs) {
    fillers.push({ time: t, open: c, high: c, low: c, close: c, volume: 0 });
  }
  return fillers;
}

// ---- scroll-back history ----
// Vela has no paging: deeper history = `setMarket({ bars })` reload. getBars records how far back
// each series reaches so the chart knows when the user has panned to the edge.

/** First load depth, and the cap (server allows 10k bars per request). */
export const HISTORY_BARS = 500;
export const MAX_HISTORY_BARS = 9_000;
/** Deepen when the view's left edge is within this share of its width from the oldest bar. */
const EDGE_SHARE = 0.1;

export type LoadedHistory = { oldestMs: number; requestedFromMs: number };
const loaded = new Map<string, LoadedHistory>();
const historyKey = (marketId: string, timeframe: string) => `${marketId}|${timeframe}`;
export const loadedHistory = (marketId: string, timeframe: string) => loaded.get(historyKey(marketId, timeframe));

/** Next `bars` depth when the view `[fromMs, toMs]` nears the oldest loaded bar; null = stay. */
export function deeperBars(view: { from: number; to: number }, h: LoadedHistory | undefined, barMs: number, nowMs: number, ratio = 1): number | null {
  if (!h || view.from > h.oldestMs + (view.to - view.from) * EDGE_SHARE) return null;
  // asked for older than the venue gave: that's the market's start, nothing more to load
  if (h.oldestMs - h.requestedFromMs > 2 * barMs) return null;
  // a bar built from smaller candles costs that many of the request's limit
  const maxBars = Math.floor(MAX_HISTORY_BARS / ratio);
  const loadedBars = Math.round((nowMs - h.oldestMs) / barMs);
  if (loadedBars >= maxBars) return null;
  return Math.min(Math.max(loadedBars * 2, HISTORY_BARS * 2), maxBars);
}

/** A venue candle replaces the forming bar unless it is for an older bar (a late final update). */
export const candleWins = (bar: OHLCV | undefined, candle: OHLCV) => !bar || candle.time >= bar.time;

/** Price axis decimals follow the market's tick (BTC $1 → none, SOL 0.001 → 3). Unknown tick → 3. */
const FALLBACK_MINTICK = 0.001;

export const deskProvider: DataProvider = {
  async getSymbolInfo(ticker: string) {
    const market = marketById(toMarketId(ticker));
    if (!market) return undefined;
    // Predictions plot 0–100 with their own % formatter; leave their axis to the zoom formula.
    const mintick = market.kind === "prediction" ? undefined : market.tick > 0 ? market.tick : FALLBACK_MINTICK;
    return { ticker, timezone: "Etc/UTC", session: "24x7", mintick };
  },

  async getBars(ticker: string, timeframe: string, range: BarRange) {
    const market = marketById(toMarketId(ticker));
    const feed = market && feedOf(timeframe, market.venue);
    const barMs = timeframeMs(timeframe);
    if (!feed || !barMs) return [];
    const to = range.to !== undefined ? Math.floor(range.to / 1000) : Math.floor(Date.now() / 1000);
    const asked = range.from !== undefined ? Math.floor(range.from / 1000) : to - ((range.limit ?? DEFAULT_BARS) * barMs) / 1000;
    // whole bars only: a built one needs all its smaller candles
    const from = feed.ratio > 1 ? barStart(asked * 1000, barMs) / 1000 : asked;
    const candles = await source.candles(market.venue, market.symbol, feed.interval, from, to).catch(() => []);
    const small = candles.map((c) => toBar(c, scaleOf(market.id)));
    const bars = feed.ratio > 1 ? foldBars(small, barMs) : small;
    if (bars[0]) {
      // keep the deepest reach: tail refreshes (recent ranges) must not shrink it
      const prev = loadedHistory(market.id, timeframe);
      loaded.set(historyKey(market.id, timeframe), {
        oldestMs: Math.min(prev?.oldestMs ?? Infinity, bars[0].time),
        requestedFromMs: Math.min(prev?.requestedFromMs ?? Infinity, from * 1000),
      });
    }
    const newest = bars.at(-1);
    const key = barKey(ticker, timeframe);
    if (newest && candleWins(lastBars.get(key), newest)) {
      lastBars.set(key, newest);
      if (feed.ratio > 1) partsOf.set(key, small.filter((b) => b.time >= newest.time));
    }
    return range.limit ? bars.slice(-range.limit) : bars;
  },

  subscribe(ticker: string, timeframe: string, onBar: (bar: OHLCV) => void) {
    const marketId = toMarketId(ticker);
    const market = marketById(marketId);
    const feed = market && feedOf(timeframe, market.venue);
    const barMs = timeframeMs(timeframe);
    if (!feed || !barMs) return () => {};
    const key = barKey(ticker, timeframe);
    const scale = scaleOf(marketId);
    const emit = (bar: OHLCV) => {
      gapFillers(lastBars.get(key), bar.time, barMs).forEach(onBar);
      lastBars.set(key, bar);
      onBar(bar);
    };
    const offCandle = onCandle(marketId, feed.interval, (c) => {
      let bar = toBar(c, scale);
      if (feed.ratio > 1) {
        if (!candleWins(lastBars.get(key), { ...bar, time: barStart(bar.time, barMs) })) return;
        const parts = withPart(partsOf.get(key) ?? [], bar, barMs);
        partsOf.set(key, parts);
        bar = foldBars(parts, barMs)[0];
      }
      if (candleWins(lastBars.get(key), bar)) emit(bar);
    });
    // store writes are batched per flush (~50ms); act only when this market's price moved
    const offTicker = useMarket.subscribe((s, prev) => {
      const last = s.tickers[marketId]?.last;
      if (last === undefined || last === prev.tickers[marketId]?.last) return;
      emit(tickBar(lastBars.get(key), last * scale, Date.now(), barMs));
    });
    return () => {
      offCandle();
      offTicker();
    };
  },
};
