import type { FundingRate as FundingPoint } from "@/gen";

export type { FundingPoint };

/** A bar in a 0–100 × 0–100 viewBox. */
export type FundingBar = FundingPoint & { x: number; y: number; width: number; height: number };

const VIEW = 100;
const BAR_FILL = 0.8;

/** Domain always includes zero so bar heights read against the zero line. */
export function fundingDomain(points: FundingPoint[]) {
  const rates = points.map((p) => p.rate);
  return { min: Math.min(0, ...rates), max: Math.max(0, ...rates) };
}

export function fundingBars(points: FundingPoint[]): { bars: FundingBar[]; zeroY: number } {
  const { min, max } = fundingDomain(points);
  const span = max - min || 1;
  const toY = (rate: number) => ((max - rate) / span) * VIEW;
  const slot = VIEW / Math.max(1, points.length);
  const zeroY = toY(0);
  const bars = points.map((p, i) => {
    const y = toY(p.rate);
    return { ...p, x: i * slot + (slot * (1 - BAR_FILL)) / 2, width: slot * BAR_FILL, y: Math.min(y, zeroY), height: Math.abs(zeroY - y) };
  });
  return { bars, zeroY };
}

const MIN_TICK_GAP = 8;

/** Axis labels: zero always, then the extremes and halfway to them where they don't overlap. */
export function fundingTicks(points: FundingPoint[]): { rate: number; y: number }[] {
  const { min, max } = fundingDomain(points);
  const ticks: { rate: number; y: number }[] = [];
  for (const rate of [0, max, min, max / 2, min / 2]) {
    const y = ((max - rate) / (max - min || 1)) * VIEW;
    if (ticks.every((t) => Math.abs(t.y - y) >= MIN_TICK_GAP)) ticks.push({ rate, y });
  }
  return ticks;
}
