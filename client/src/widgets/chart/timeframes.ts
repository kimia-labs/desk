import type { OHLCV } from "@luxalgo/vela";
import type { Interval } from "@/data/source";
import type { Venue } from "@/model";

// Which candles draw a chart timeframe. Venues differ, so what one doesn't serve is built from its smaller candles:
// Hyperliquid and Pacifica serve 3m and 30m, Phoenix 30m only, spot and predictions neither. Weeks are always built
// from days, since Hyperliquid's own start on Thursday and Pacifica's on Monday.

type Feed = { interval: Interval; s: number };
const FEEDS: Record<string, Feed> = {
  "1S": { interval: "1s", s: 1 },
  "1": { interval: "1m", s: 60 },
  "3": { interval: "3m", s: 180 },
  "5": { interval: "5m", s: 300 },
  "15": { interval: "15m", s: 900 },
  "30": { interval: "30m", s: 1800 },
  "60": { interval: "1h", s: 3600 },
  "240": { interval: "4h", s: 14_400 },
  D: { interval: "1d", s: 86_400 },
};
const WEEK_MS = 7 * 86_400_000;
/** 1970-01-05, the first Monday: weeks start on Monday 00:00 UTC, as on other charts. */
const FIRST_MONDAY_MS = 4 * 86_400_000;

const HAS_3M: Venue[] = ["hyperliquid", "pacifica"];
const HAS_30M: Venue[] = ["hyperliquid", "pacifica", "phoenix"];

/** Bar length in ms (undefined for unknown codes). */
export const timeframeMs = (timeframe: string) => (timeframe === "W" ? WEEK_MS : FEEDS[timeframe] ? FEEDS[timeframe].s * 1000 : undefined);

/** The candles to ask the venue for, and how many make one bar. */
export function feedOf(timeframe: string, venue: Venue): { interval: Interval; ratio: number } | undefined {
  if (timeframe === "W") return { interval: "1d", ratio: 7 };
  if (timeframe === "3" && !HAS_3M.includes(venue)) return { interval: "1m", ratio: 3 };
  if (timeframe === "30" && !HAS_30M.includes(venue)) return { interval: "15m", ratio: 2 };
  return FEEDS[timeframe] && { interval: FEEDS[timeframe].interval, ratio: 1 };
}

/** Start of the bar holding `ms`. */
export function barStart(ms: number, barMs: number) {
  const offset = barMs === WEEK_MS ? FIRST_MONDAY_MS : 0;
  return Math.floor((ms - offset) / barMs) * barMs + offset;
}

/** Smaller bars, oldest first, joined into bars of `barMs`. */
export function foldBars(bars: OHLCV[], barMs: number): OHLCV[] {
  const out: OHLCV[] = [];
  for (const b of bars) {
    const time = barStart(b.time, barMs);
    const bar = out.at(-1);
    if (bar?.time !== time) out.push({ ...b, time });
    else out[out.length - 1] = { ...bar, high: Math.max(bar.high, b.high), low: Math.min(bar.low, b.low), close: b.close, volume: (bar.volume ?? 0) + (b.volume ?? 0) };
  }
  return out;
}

/** `parts` = the small bars of the newest big bar. A live one replaces its older self; one from an older big bar changes nothing. */
export function withPart(parts: OHLCV[], part: OHLCV, barMs: number): OHLCV[] {
  const time = barStart(part.time, barMs);
  const newest = parts.length ? barStart(parts[0].time, barMs) : -Infinity;
  if (time < newest) return parts;
  if (time > newest) return [part];
  return [...parts.filter((p) => p.time !== part.time), part].sort((a, b) => a.time - b.time);
}
