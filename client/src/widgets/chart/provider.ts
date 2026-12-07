import type { BarRange, DataProvider, OHLCV } from "@luxalgo/vela";
import type { Candle } from "@/model";
import { onCandle } from "@/data/connect";
import { source, type Interval } from "@/data/source";
import { marketById } from "@/store/market";

// Vela ↔ DataSource. Vela speaks ms + its timeframe codes; the source speaks unix seconds + intervals.
// Predictions plot as Yes probability 0–100.

export const PROVIDER = "desk";
const DEFAULT_BARS = 500;

const INTERVALS: Record<string, { interval: Interval; s: number }> = {
  "1": { interval: "1m", s: 60 },
  "5": { interval: "5m", s: 300 },
  "15": { interval: "15m", s: 900 },
  "60": { interval: "1h", s: 3600 },
  "240": { interval: "4h", s: 14_400 },
  D: { interval: "1d", s: 86_400 },
};

/** Timeframe code → source interval (chart widget declares the candle sub with it). */
export const toInterval = (timeframe: string) => INTERVALS[timeframe]?.interval;

/** Vela symbols can't hold a second ":", so the venue separator becomes the first "-". */
export const toSymbol = (marketId: string) => `${PROVIDER}:${marketId.replace(":", "-")}`;
const toMarketId = (ticker: string) => ticker.replace(`${PROVIDER}:`, "").replace("-", ":");

function toBar(c: Candle, scale: number): OHLCV {
  return { time: c.time * 1000, open: c.open * scale, high: c.high * scale, low: c.low * scale, close: c.close * scale, volume: c.volume };
}

const scaleOf = (marketId: string) => (marketById(marketId)?.kind === "prediction" ? 100 : 1);

export const deskProvider: DataProvider = {
  async getBars(ticker: string, timeframe: string, range: BarRange) {
    const market = marketById(toMarketId(ticker));
    const tf = INTERVALS[timeframe];
    if (!market || !tf) return [];
    const to = range.to !== undefined ? Math.floor(range.to / 1000) : Math.floor(Date.now() / 1000);
    const from = range.from !== undefined ? Math.floor(range.from / 1000) : to - (range.limit ?? DEFAULT_BARS) * tf.s;
    const candles = await source.candles(market.venue, market.symbol, tf.interval, from, to).catch(() => []);
    const bars = candles.map((c) => toBar(c, scaleOf(market.id)));
    return range.limit ? bars.slice(-range.limit) : bars;
  },

  subscribe(ticker: string, timeframe: string, onBar: (bar: OHLCV) => void) {
    const marketId = toMarketId(ticker);
    const tf = INTERVALS[timeframe];
    if (!tf) return () => {};
    return onCandle(marketId, tf.interval, (c) => onBar(toBar(c, scaleOf(marketId))));
  },
};
