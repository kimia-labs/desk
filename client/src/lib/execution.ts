import type { Candle, JournalEntry, OrderSide } from "@/model";

export type FairBasis = "candle" | "mid" | "mark";
export type ExecRow = {
  entry: JournalEntry;
  fairPx: number;
  basis: FairBasis;
  bps: number;
  costUsd: number;
};
export type ExecReport = {
  rows: ExecRow[];
  /** Trades with no fair price. */
  excluded: number;
  totalCostUsd: number;
  medianBps: {
    byVenue: Record<string, number>;
    bySize: Record<string, number>;
  };
  /** Over every timed trade, priced or not. */
  medianMs: Record<string, number>;
};

export const SPOT_LOOKBACK_SECS = 60;

/** Positive = cost. */
export function slippage(side: OrderSide, fillPx: number, fairPx: number, size: number) {
  const sign = side === "buy" ? 1 : -1;
  return {
    bps: (sign * (fillPx - fairPx) * 1e4) / fairPx,
    costUsd: sign * (fillPx - fairPx) * size,
  };
}

/** `t` = swap blockTime (s). The bar at floor(t) holds the swap itself, so it is skipped. */
export function spotFair(candles: Candle[], t: number): number | undefined {
  const cut = Math.floor(t);
  return candles.filter((c) => c.time < cut && c.time >= t - SPOT_LOOKBACK_SECS).sort((a, b) => b.time - a.time)[0]?.close;
}

/** No CoinGecko fallback: perp vs wrapped spot is basis, not slippage. */
export function perpFair(e: JournalEntry): { px: number; basis: FairBasis } | undefined {
  if (e.preMid) return { px: e.preMid, basis: "mid" };
  if (e.preMark) return { px: e.preMark, basis: "mark" };
}

export function sizeBucket(notionalUsd: number) {
  return notionalUsd < 1_000 ? "< $1k" : notionalUsd < 10_000 ? "$1k–10k" : "≥ $10k";
}

/** `candlesFor`: 1 s pool bars around a spot entry's blockTime. */
export function executionReport(entries: JournalEntry[], candlesFor: (e: JournalEntry) => Candle[]): ExecReport {
  const rows: ExecRow[] = [];
  for (const entry of entries) {
    const fair =
      entry.venue === "solana"
        ? entry.blockTime === undefined
          ? perpFair(entry) // no swap time to look up a candle: the quote's reference price
          : {
              px: spotFair(candlesFor(entry), entry.blockTime),
              basis: "candle" as const,
            }
        : perpFair(entry);
    if (!fair?.px) continue;
    rows.push({
      entry,
      fairPx: fair.px,
      basis: fair.basis,
      ...slippage(entry.side, entry.fillPx, fair.px, entry.size),
    });
  }
  return {
    rows,
    excluded: entries.length - rows.length,
    totalCostUsd: rows.reduce((s, r) => s + r.costUsd, 0),
    medianBps: {
      byVenue: medianBy(rows, (r) => r.entry.venue, (r) => r.bps),
      bySize: medianBy(rows, (r) => sizeBucket(r.entry.fillPx * r.entry.size), (r) => r.bps),
    },
    medianMs: medianBy(entries.filter((e) => e.latencyMs !== undefined), (e) => e.venue, (e) => e.latencyMs!),
  };
}

function medianBy<T>(rows: T[], key: (r: T) => string, value: (r: T) => number) {
  const groups: Record<string, number[]> = {};
  for (const r of rows) (groups[key(r)] ??= []).push(value(r));
  return Object.fromEntries(Object.entries(groups).map(([k, v]) => [k, median(v)]));
}

function median(xs: number[]) {
  const s = [...xs].sort((a, b) => a - b);
  const m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}
