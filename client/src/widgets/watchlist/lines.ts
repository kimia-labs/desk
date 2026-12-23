import type { Candle } from "@/model";

export type Line = { id: string; label: string; points: { time: number; change: number }[]; last: number };

/** Each market's closes as change since its first bar, best performer first. Markets without two bars are left out. */
export function compareLines(series: { id: string; label: string; candles: Candle[] }[]): Line[] {
  return series
    .flatMap(({ id, label, candles }) => {
      const bars = candles.filter((c) => c.close > 0).sort((a, b) => a.time - b.time);
      if (bars.length < 2) return [];
      const points = bars.map((c) => ({ time: c.time, change: c.close / bars[0].close - 1 }));
      return [{ id, label, points, last: points[points.length - 1].change }];
    })
    .sort((a, b) => b.last - a.last);
}

/** Every `step`th point counted back from the newest, plus the first, so hourly noise doesn't bury the shape. */
export function thin<T>(points: T[], step: number): T[] {
  return points.filter((_, i) => i === 0 || (points.length - 1 - i) % step === 0);
}

/** SVG path that rounds each corner between points and ends exactly on the last one. */
export function smoothPath(p: { x: number; y: number }[]): string {
  const mids = p.slice(1, -1).map((q, i) => `Q${q.x},${q.y} ${(q.x + p[i + 2].x) / 2},${(q.y + p[i + 2].y) / 2}`);
  const end = p[p.length - 1];
  return `M${p[0].x},${p[0].y} ${mids.join(" ")} L${end.x},${end.y}`;
}
