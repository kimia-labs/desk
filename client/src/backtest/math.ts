import { isToken } from "@/lib/venueSpot";
import type { BtPoint, BtStats, BtTrade, CohortSpec, Market, RunSpec } from "@/gen";
import { formatNumber, formatSignedUsd, formatUsd, shortKey } from "@/lib/format";

// Pure helpers for the Backtest window: run form ranges, labels, equity geometry, trade outcomes.

export const INTERVALS = ["1m", "5m", "15m", "1h", "4h", "1d"] as const;
export type BtInterval = (typeof INTERVALS)[number];
export const INTERVAL_S: Record<BtInterval, number> = { "1m": 60, "5m": 300, "15m": 900, "1h": 3600, "4h": 14_400, "1d": 86_400 };

export const RANGE_PRESETS = ["30d", "90d", "1y"] as const;
export type RangePreset = (typeof RANGE_PRESETS)[number] | "custom";
const PRESET_DAYS: Record<(typeof RANGE_PRESETS)[number], number> = { "30d": 30, "90d": 90, "1y": 365 };
const DAY_S = 86_400;

/** Preset → [from, to] in unix s, ending at the last whole hour before `nowMs`. */
export function presetRange(preset: (typeof RANGE_PRESETS)[number], nowMs: number): { from: number; to: number } {
  const to = Math.floor(nowMs / 1000 / 3600) * 3600;
  return { from: to - PRESET_DAYS[preset] * DAY_S, to };
}

export type RunForm = {
  /** market ids; the first is traded */
  markets: string[];
  interval: BtInterval;
  range: RangePreset;
  /** custom range, yyyy-mm-dd (UTC) */
  from: string;
  to: string;
  capital: string;
  slippageBps: string;
};

/** Form → spec, or the first problem as a message. A custom end date is inclusive. */
export function specOf(form: RunForm, strategy: string | null, nowMs: number): RunSpec | string {
  if (!strategy) return "Pick a strategy";
  if (!form.markets.length) return "Pick a market";
  const capital = Number(form.capital);
  if (!(capital > 0)) return "Capital must be above 0";
  const slippageBps = Number(form.slippageBps || 0);
  if (!(slippageBps >= 0 && slippageBps <= 500)) return "Slippage must be 0–500 bps";
  let range = form.range === "custom" ? null : presetRange(form.range, nowMs);
  if (!range) {
    const from = Date.parse(`${form.from}T00:00:00Z`) / 1000;
    const to = Math.min(Date.parse(`${form.to}T00:00:00Z`) / 1000 + DAY_S, Math.floor(nowMs / 1000));
    if (!Number.isFinite(from) || !Number.isFinite(to)) return "Pick both dates";
    if (from >= to) return "Start date must be before the end date";
    range = { from, to };
  }
  return { strategy, markets: form.markets, interval: form.interval, ...range, capital, slippageBps };
}

export const HORIZONS = ["1d", "3d", "7d"] as const;
export type Horizon = (typeof HORIZONS)[number];
export const HORIZON_S: Record<Horizon, number> = { "1d": DAY_S, "3d": 3 * DAY_S, "7d": 7 * DAY_S };
export const MAX_COHORT_POOLS = 40;
/** Server refuses cohorts above this (`COHORT_MAX_CREDITS`). */
export const COHORT_MAX_CREDITS = 1_000;

/** Recorded launches to backtest: launched between the dates (yyyy-mm-dd UTC, end inclusive). */
export type CohortForm = { from: string; to: string; horizon: Horizon; maxPools: string };

/** Launch window in unix s, or the problem. */
export function cohortWindow(c: CohortForm): { from: number; to: number } | string {
  const from = Date.parse(`${c.from}T00:00:00Z`) / 1000;
  const to = Date.parse(`${c.to}T00:00:00Z`) / 1000 + DAY_S - 1;
  if (!Number.isFinite(from) || !Number.isFinite(to)) return "Pick both launch dates";
  if (from > to) return "Launch start must be before the end";
  return { from, to };
}

/** Forms → cohort spec (interval, capital, slippage from the run form), or the first problem. */
export function cohortSpecOf(form: RunForm, c: CohortForm, strategy: string | null): CohortSpec | string {
  // specOf's strategy, capital and slippage checks; markets and range don't apply
  const base = specOf({ ...form, markets: ["-"], range: "30d" }, strategy, 0);
  if (typeof base === "string") return base;
  const window = cohortWindow(c);
  if (typeof window === "string") return window;
  const maxPools = Number(c.maxPools);
  if (!(Number.isInteger(maxPools) && maxPools >= 1 && maxPools <= MAX_COHORT_POOLS)) return `Pools must be 1–${MAX_COHORT_POOLS}`;
  const { strategy: name, interval, capital, slippageBps } = base;
  return { strategy: name, dexes: [], createdFrom: window.from, createdTo: window.to, horizonSecs: HORIZON_S[c.horizon], interval, capital, slippageBps, maxPools };
}

/** Σ ceil(bars / 1000) per pool, every range counted as uncached. */
export const cohortCredits = (pools: number, spec: Pick<CohortSpec, "horizonSecs" | "interval">) =>
  pools * Math.ceil(spec.horizonSecs / (INTERVAL_S[spec.interval as BtInterval] ?? 3600) / 1000);

/** "pacifica:BTC" → "BTC-PERP", "solana:{mint}" → "9BB6…pump-SPOT". */
export function marketShort(id: string) {
  const symbol = id.slice(id.indexOf(":") + 1);
  return id.startsWith("solana:") ? `${shortKey(symbol)}-SPOT` : `${symbol}-PERP`;
}

/** Markets the Run bar offers: perps and spot tokens not picked yet. */
export const pickable = (markets: Market[], chosen: string[]) =>
  markets.filter((m) => (m.kind === "perp" || isToken(m)) && !chosen.includes(m.id));

/** "90d", "1y" or "2.5y" for a range in unix s. */
export function rangeLabel(from: number, to: number) {
  const days = Math.round((to - from) / DAY_S);
  if (days < 365) return `${days}d`;
  const years = days / 365;
  return `${formatNumber(years, Number.isInteger(years) ? 0 : 1)}y`;
}

/** "BTC-PERP +1 · 1h · 90d · $10,000" */
export function specSubtitle(spec: RunSpec) {
  const [first, ...rest] = spec.markets;
  const markets = first ? marketShort(first) + (rest.length ? ` +${rest.length}` : "") : "No market";
  return [markets, spec.interval, rangeLabel(spec.from, spec.to), formatUsd(spec.capital, 0)].join(" · ");
}

/** Bars a run covers (the engine fetches every bar in [from, to]). */
export function barCount(spec: RunSpec) {
  const s = INTERVAL_S[spec.interval as BtInterval] ?? 3600;
  return Math.max(0, Math.floor((spec.to - spec.from) / s));
}

// ---------- equity ----------

export type Drawdown = {
  /** index of the peak the drop started from */
  start: number;
  /** index of the lowest point */
  trough: number;
  /** index where equity got back to the peak, or the last index */
  end: number;
  peak: number;
  /** fraction of the peak, positive */
  depth: number;
};

/** Every stretch below the running peak, in time order. */
export function drawdowns(points: BtPoint[]): Drawdown[] {
  const out: Drawdown[] = [];
  let peakAt = 0;
  let open = null as Drawdown | null;
  for (let i = 1; i < points.length; i++) {
    const equity = points[i].equity;
    const peak = points[peakAt].equity;
    if (equity >= peak) {
      if (open) out.push({ ...open, end: i });
      open = null;
      peakAt = i;
      continue;
    }
    const depth = peak > 0 ? (peak - equity) / peak : 0;
    if (!open) open = { start: peakAt, trough: i, end: i, peak, depth };
    else if (depth > open.depth) open = { ...open, trough: i, depth };
  }
  if (open) out.push({ ...open, end: points.length - 1 });
  return out;
}

export const biggest = (dds: Drawdown[]) => dds.reduce<Drawdown | undefined>((a, d) => (!a || d.depth > a.depth ? d : a), undefined);

export type Marker = { label: "Start" | "Peak" | "Trough" | "End"; index: number; equity: number };

/** Start / Peak / Trough / End, in time order. Trough = bottom of the biggest drawdown (else the lowest point). */
export function equityMarkers(points: BtPoint[]): Marker[] {
  if (!points.length) return [];
  let peak = 0;
  let low = 0;
  points.forEach((p, i) => {
    if (p.equity > points[peak].equity) peak = i;
    if (p.equity < points[low].equity) low = i;
  });
  const trough = biggest(drawdowns(points))?.trough ?? low;
  const last = points.length - 1;
  const mid: Marker[] = [
    { label: "Peak" as const, index: peak, equity: points[peak].equity },
    { label: "Trough" as const, index: trough, equity: points[trough].equity },
  ].sort((a, b) => a.index - b.index);
  return [{ label: "Start", index: 0, equity: points[0].equity }, ...mid, { label: "End", index: last, equity: points[last].equity }];
}

export type Plot = {
  line: string;
  area: string;
  /** drawdown polygons; `worst` marks the biggest */
  /** `x`/`y` = the trough, `peakY` = the level it fell from */
  dips: { d: string; worst: boolean; depth: number; x: number; y: number; peakY: number }[];
  x: (i: number) => number;
  y: (v: number) => number;
};

/**
 * Pixel-space paths for an equity curve in a `w`×`h` box (`top` px kept free for pills). `domain`
 * lets a compared run share the y scale. Drawdowns shallower than `minDepth` aren't drawn.
 */
export function equityPlot(points: BtPoint[], w: number, h: number, top: number, domain?: [number, number], minDepth = 0.005): Plot | null {
  if (points.length < 2 || w <= 0) return null;
  const [lo, hi] = domain ?? equityDomain([points]);
  const span = hi - lo || 1;
  const last = points.length - 1;
  const x = (i: number) => (i / last) * w;
  const y = (v: number) => top + (1 - (v - lo) / span) * (h - top);
  const pts = points.map((p, i) => `${x(i).toFixed(1)},${y(p.equity).toFixed(1)}`);
  const line = `M${pts.join("L")}`;
  const area = `${line}L${w},${h}L0,${h}Z`;
  const dds = drawdowns(points);
  const worst = biggest(dds);
  const dips = dds
    .filter((d) => d.depth >= minDepth)
    .map((d) => {
      const peakY = y(d.peak);
      const lower = [];
      for (let i = d.end; i >= d.start; i--) lower.push(`${x(i).toFixed(1)},${y(points[i].equity).toFixed(1)}`);
      return {
        d: `M${x(d.start).toFixed(1)},${peakY.toFixed(1)}L${x(d.end).toFixed(1)},${peakY.toFixed(1)}L${lower.join("L")}Z`,
        worst: d === worst,
        depth: d.depth,
        x: x(d.trough),
        y: y(points[d.trough].equity),
        peakY,
      };
    });
  return { line, area, dips, x, y };
}

/** [min, max] equity over every curve, padded 4% so lines don't touch the edges. */
export function equityDomain(curves: BtPoint[][]): [number, number] {
  const all = curves.flat().map((p) => p.equity);
  const lo = Math.min(...all);
  const hi = Math.max(...all);
  const pad = (hi - lo) * 0.04 || Math.abs(hi) * 0.01 || 1;
  return [lo - pad, hi + pad];
}

// ---------- trades ----------

export type Outcome = "win" | "loss" | "liquidated" | "open";
export const OUTCOMES: Outcome[] = ["win", "loss", "liquidated", "open"];

export const outcomeOf = (t: BtTrade): Outcome => (t.exitTime === undefined ? "open" : t.liquidated ? "liquidated" : t.pnl > 0 ? "win" : "loss");

export function outcomeCounts(trades: BtTrade[]): Record<Outcome, number> {
  const c: Record<Outcome, number> = { win: 0, loss: 0, liquidated: 0, open: 0 };
  for (const t of trades) c[outcomeOf(t)] += 1;
  return c;
}

export const MAX_DOTS = 400;

/** One dot per trade up to 400, else 1 dot = N trades. Every non-empty outcome keeps ≥ 1 dot. */
export function dotGrid(counts: Record<Outcome, number>) {
  const total = OUTCOMES.reduce((s, o) => s + counts[o], 0);
  const per = total > MAX_DOTS ? Math.ceil(total / MAX_DOTS) : 1;
  const dots = OUTCOMES.flatMap((o) => Array<Outcome>(Math.ceil(counts[o] / per)).fill(o));
  return { per, dots };
}

/** One computed fact about the trades for the ✦ line, or null when there's nothing to say. */
export function insight(trades: BtTrade[], stats: BtStats): string | null {
  if (!trades.length) return "No trades: the entry conditions never fired in this range";
  const liq = trades.filter((t) => t.liquidated);
  if (liq.length) {
    const cost = liq.reduce((s, t) => s + t.pnl, 0);
    return `${liq.length} liquidation${liq.length > 1 ? "s" : ""} cost ${formatSignedUsd(cost, 0)}`;
  }
  const grossWins = trades.reduce((s, t) => s + Math.max(0, t.pnl + t.fees), 0);
  if (grossWins > 0 && stats.fees / grossWins >= 0.25) return `Fees ate ${Math.round((stats.fees / grossWins) * 100)}% of gross profit`;
  const bySide = (side: BtTrade["side"]) => trades.filter((t) => t.side === side).reduce((s, t) => s + t.pnl, 0);
  const long = bySide("long");
  const short = bySide("short");
  if (trades.some((t) => t.side === "short") && trades.some((t) => t.side === "long") && Math.sign(long) !== Math.sign(short)) {
    return `Longs ${formatSignedUsd(long, 0)}, shorts ${formatSignedUsd(short, 0)}`;
  }
  const wins = trades.filter((t) => outcomeOf(t) === "win");
  const losses = trades.filter((t) => outcomeOf(t) === "loss");
  if (wins.length && losses.length) {
    const avg = (ts: BtTrade[]) => ts.reduce((s, t) => s + t.pnl, 0) / ts.length;
    return `Average win ${formatSignedUsd(avg(wins), 0)} vs average loss ${formatSignedUsd(avg(losses), 0)}`;
  }
  return null;
}

/** "Mar 3" */
export const shortDate = (unixS: number) => new Date(unixS * 1000).toLocaleDateString("en-US", { month: "short", day: "numeric" });
