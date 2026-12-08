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

export type ChartPaths = { line: string; area: string; min: number; max: number };

/** SVG line + filled area for equity over time, scaled into a width x height box. Needs 2+ points. */
export function equityPaths(points: EquityPoint[], width: number, height: number): ChartPaths | null {
  if (points.length < 2) return null;
  const values = points.map((p) => p.totalEquityUsd);
  const min = Math.min(...values);
  const max = Math.max(...values);
  const t0 = points[0].time;
  const tSpan = points[points.length - 1].time - t0 || 1;
  const vSpan = max - min || 1;
  const coords = points.map((p) => {
    const x = ((p.time - t0) / tSpan) * width;
    const y = max === min ? height / 2 : height - ((p.totalEquityUsd - min) / vSpan) * height;
    return `${round(x)},${round(y)}`;
  });
  const line = `M${coords.join("L")}`;
  const area = `${line}L${width},${height}L0,${height}Z`;
  return { line, area, min, max };
}

const round = (n: number) => Math.round(n * 100) / 100;
