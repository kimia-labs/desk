import type { BarRange, DataProvider, OHLCV } from "@luxalgo/vela";
import type { Market } from "@/model";
import { MARKET_BY_ID, seedPrice } from "@/mock/catalog";
import { useMarket } from "@/store/market";

// In-memory bars per (market, timeframe): random-walk history ending at the live ticker,
// then the forming bar follows ticker updates. Module-level so remounts reuse the series.

export const PROVIDER = "mock";
const HISTORY_BARS = 500;
const DAY_MS = 86_400_000;
const TIMEFRAME_MS: Record<string, number> = { "1": 60_000, "5": 300_000, "15": 900_000, "60": 3_600_000, "240": 14_400_000, D: DAY_MS };

const series = new Map<string, OHLCV[]>();

/** Vela symbols can't hold a second ":", so the venue separator becomes the first "-". */
export const toSymbol = (marketId: string) => `${PROVIDER}:${marketId.replace(":", "-")}`;
const toMarketId = (ticker: string) => ticker.replace(`${PROVIDER}:`, "").replace("-", ":");

const isPrediction = (market: Market) => market.kind === "prediction";

/** Plotted value: USD for perps, Yes probability 0–100 for predictions. */
function liveValue(market: Market) {
  const last = useMarket.getState().tickers[market.id]?.last ?? seedPrice(market);
  return isPrediction(market) ? last * 100 : last;
}

function step(market: Market, value: number, tfMs: number) {
  const noise = (Math.random() - 0.5) * 2 * Math.sqrt(tfMs / 60_000);
  if (isPrediction(market)) return Math.min(99, Math.max(1, value + Math.max(-3, Math.min(3, noise * 0.15))));
  return value * (1 + noise * 0.0008);
}

function barVolume(market: Market, tfMs: number) {
  const daily = useMarket.getState().tickers[market.id]?.volume24h ?? 1_000_000;
  return daily * (tfMs / DAY_MS) * (0.4 + Math.random() * 1.2);
}

/** Walks backward from the live value so the newest close matches the ticker. */
function buildHistory(market: Market, tfMs: number): OHLCV[] {
  const bars: OHLCV[] = [];
  let close = liveValue(market);
  let time = Math.floor(Date.now() / tfMs) * tfMs;
  for (let i = 0; i < HISTORY_BARS; i++, time -= tfMs) {
    const open = step(market, close, tfMs);
    const wick = Math.abs(open - close) * Math.random() + Math.abs(close) * 0.0004;
    bars.push({ time, open, close, high: Math.max(open, close) + wick, low: Math.min(open, close) - wick, volume: barVolume(market, tfMs) });
    close = open;
  }
  return bars.reverse();
}

function getSeries(marketId: string, timeframe: string) {
  const market = MARKET_BY_ID.get(marketId);
  const tfMs = TIMEFRAME_MS[timeframe];
  if (!market || !tfMs) return undefined;
  const key = `${marketId}|${timeframe}`;
  let bars = series.get(key);
  if (!bars) {
    bars = buildHistory(market, tfMs);
    series.set(key, bars);
  }
  return { market, tfMs, bars };
}

/** Same bucket → move close/high/low; new bucket → append a bar opening at the last close. */
function applyTick(market: Market, tfMs: number, bars: OHLCV[]): OHLCV {
  const value = liveValue(market);
  const bucket = Math.floor(Date.now() / tfMs) * tfMs;
  const last = bars[bars.length - 1];
  if (last.time === bucket) {
    last.close = value;
    last.high = Math.max(last.high, value);
    last.low = Math.min(last.low, value);
    last.volume = (last.volume ?? 0) + barVolume(market, tfMs) / 60;
    return { ...last };
  }
  const bar = { time: bucket, open: last.close, high: Math.max(last.close, value), low: Math.min(last.close, value), close: value, volume: 0 };
  bars.push(bar);
  return { ...bar };
}

export const mockProvider: DataProvider = {
  async getBars(ticker: string, timeframe: string, range: BarRange) {
    const found = getSeries(toMarketId(ticker), timeframe);
    if (!found) return [];
    const inRange = found.bars.filter((b) => (range.from === undefined || b.time >= range.from) && (range.to === undefined || b.time <= range.to));
    return (range.limit ? inRange.slice(-range.limit) : inRange).map((b) => ({ ...b }));
  },

  subscribe(ticker: string, timeframe: string, onBar: (bar: OHLCV) => void) {
    const marketId = toMarketId(ticker);
    const found = getSeries(marketId, timeframe);
    if (!found) return () => {};
    return useMarket.subscribe((s, prev) => {
      if (s.tickers[marketId] === prev.tickers[marketId]) return;
      onBar(applyTick(found.market, found.tfMs, found.bars));
    });
  },
};
