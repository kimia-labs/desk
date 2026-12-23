import type { Candle } from "@/model";
import { source } from "@/data/source";
import { exposureKey, isStable, type Exposure } from "./exposure";

export type VarReport = {
  var95: number;
  var99: number;
  es95: number;
  /** USD gross the scenarios cover, of `grossUsd` */
  coveredUsd: number;
  grossUsd: number;
  scenarios: number;
  /** short history: left out of the VaR */
  notEstimated: Exposure[];
};

const DAY = 86_400;
const LOOKBACK = 90;
const MIN_SCENARIOS = 60;

/** Hyndman–Fan type 7 (numpy / R default). */
export function quantile(xs: number[], p: number): number {
  const s = [...xs].sort((a, b) => a - b);
  const h = (s.length - 1) * p;
  const lo = Math.floor(h);
  return lo + 1 < s.length ? s[lo] + (h - lo) * (s[lo + 1] - s[lo]) : s[lo];
}

/** date (unix s) → log return, inside the lookback; gap and zero-volume bars give no return. */
function dailyReturns(candles: Candle[], from: number, today: number): Map<number, number> {
  const bars = candles.filter((c) => c.time < today).sort((a, b) => a.time - b.time);
  const out = new Map<number, number>();
  for (let i = 1; i < bars.length; i++) {
    const [a, b] = [bars[i - 1], bars[i]];
    if (b.time < from || b.time - a.time !== DAY || !(a.volume > 0 && b.volume > 0 && a.close > 0 && b.close > 0)) continue;
    out.set(b.time, Math.log(b.close / a.close));
  }
  return out;
}

/** 1-day historical-simulation VaR, delta-linear. `series` is keyed by `exposureKey`; `nowSec` in unix seconds. */
export function historicalVar(exps: Exposure[], series: Record<string, Candle[]>, nowSec: number): VarReport {
  const today = Math.floor(nowSec / DAY) * DAY;
  const from = today - LOOKBACK * DAY;
  const allDates = Array.from({ length: LOOKBACK }, (_, i) => from + i * DAY);
  const risky = exps.filter((e) => !isStable(e)).map((e) => ({ e, r: dailyReturns(series[exposureKey(e.market)] ?? [], from, today) }));
  const notEstimated: Exposure[] = [];
  let dates = allDates;
  for (;;) {
    dates = allDates.filter((d) => risky.every(({ r }) => r.has(d)));
    if (dates.length >= MIN_SCENARIOS || risky.length === 0) break;
    const worst = risky.reduce((a, b) => (b.r.size < a.r.size ? b : a));
    risky.splice(risky.indexOf(worst), 1);
    notEstimated.push(worst.e);
  }
  const losses = dates.map((d) => risky.reduce((s, { e, r }) => s + e.usd * (Math.exp(r.get(d)!) - 1), 0));
  const gross = (xs: Exposure[]) => xs.reduce((s, e) => s + Math.abs(e.usd), 0);
  const grossUsd = gross(exps);
  const base = { coveredUsd: grossUsd - gross(notEstimated), grossUsd, scenarios: losses.length, notEstimated };
  if (losses.length === 0) return { ...base, var95: 0, var99: 0, es95: 0 };
  const var95 = -quantile(losses, 0.05);
  const tail = losses.filter((l) => l <= -var95);
  return { ...base, var95, var99: -quantile(losses, 0.01), es95: -tail.reduce((s, l) => s + l, 0) / tail.length };
}

/** Daily bars for every non-stable exposure; a failed fetch is an empty series (flagged short history). */
export async function fetchSeries(exps: Exposure[], nowSec = Date.now() / 1000): Promise<Record<string, Candle[]>> {
  const from = (Math.floor(nowSec / DAY) - LOOKBACK - 2) * DAY;
  const entries = await Promise.all(
    exps.filter((e) => !isStable(e)).map(async ({ market: m }) => {
      const bars = m.venue === "merged" ? [] : await source.candles(m.venue, m.symbol, "1d", from, Math.floor(nowSec)).catch(() => []);
      return [exposureKey(m), bars] as const;
    }),
  );
  return Object.fromEntries(entries);
}

export const portfolioVar = async (exps: Exposure[]): Promise<VarReport> => historicalVar(exps, await fetchSeries(exps), Date.now() / 1000);
