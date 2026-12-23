import type { EquityPoint } from "@/gen";

export const HIDDEN_AMOUNT = "••••";

export const maskAmount = (text: string, hidden: boolean) => (hidden ? HIDDEN_AMOUNT : text);

/** uPnL as a fraction of what was put in (equity before the open PnL); null when nothing was. */
export function returnFraction(equityUsd: number, uPnl: number): number | null {
  const costBasis = equityUsd - uPnl;
  return costBasis > 0 ? uPnl / costBasis : null;
}

const HOUR_MS = 3_600_000;
const DAY_MS = 24 * HOUR_MS;

export const EQUITY_RANGES = ["24h", "7d", "30d", "All"] as const;
export type EquityRange = (typeof EQUITY_RANGES)[number];

const RANGE_MS: Record<EquityRange, number | null> = { "24h": DAY_MS, "7d": 7 * DAY_MS, "30d": 30 * DAY_MS, All: null };

export function rangeStart(range: EquityRange, now: number): number {
  const span = RANGE_MS[range];
  return span === null ? 0 : now - span;
}

export type ChartPaths = { line: string; area: string; bridge: string; min: number; max: number; gaps: number };

/** Desk logs at least every 4 minutes while open (app.rs EQUITY_LOG_EVERY): longer apart means it was closed. */
const GAP_MS = 10 * 60_000;

/** SVG line + filled area for equity over time, scaled into a width x height box. `bridge` joins the ends where Desk was closed: nothing is known there. Needs 2+ points. */
export function equityPaths(points: EquityPoint[], width: number, height: number): ChartPaths | null {
  if (points.length < 2) return null;
  const values = points.map((p) => p.totalEquityUsd);
  const min = values.reduce((a, b) => Math.min(a, b));
  const max = values.reduce((a, b) => Math.max(a, b));
  const t0 = points[0].time;
  const tSpan = points[points.length - 1].time - t0 || 1;
  const vSpan = max - min || 1;
  const runs: { x: number; y: number }[][] = [];
  points.forEach((p, i) => {
    if (i === 0 || p.time - points[i - 1].time > GAP_MS) runs.push([]);
    const y = max === min ? height / 2 : height - ((p.totalEquityUsd - min) / vSpan) * height;
    runs[runs.length - 1].push({ x: round(((p.time - t0) / tSpan) * width), y: round(y) });
  });
  const lines = runs.map((r) => {
    // a lone point between two gaps: a short dash, a zero-length line doesn't show
    const drawn = r.length > 1 ? r : [r[0], { ...r[0], x: r[0].x + 1 }];
    return `M${drawn.map((c) => `${c.x},${c.y}`).join("L")}`;
  });
  return {
    line: lines.join(""),
    area: `M${runs.flat().map((c) => `${c.x},${c.y}`).join("L")}L${width},${height}L0,${height}Z`,
    bridge: runs.slice(1).map((r, i) => `M${runs[i][runs[i].length - 1].x},${runs[i][runs[i].length - 1].y}L${r[0].x},${r[0].y}`).join(""),
    min,
    max,
    gaps: runs.length - 1,
  };
}

const round = (n: number) => Math.round(n * 100) / 100;
