import type { PoolWindow } from "@/model";

/** "m5" → 1/12 h, "h24" → 24 h. */
const hours = (window: string) => Number(window.slice(1)) / (window[0] === "m" ? 60 : 1);

/** Average USD traded per hour in each window, longest window first, so the right edge is "now". */
export const flow = (windows: PoolWindow[]) =>
  windows
    .map((w) => ({ window: w.window, hours: hours(w.window), buy: w.buyUsd / hours(w.window), sell: w.sellUsd / hours(w.window) }))
    .sort((a, b) => b.hours - a.hours);

/** Smooth band from the centre line `y0` out to `ys` (one per x), closed for filling. */
export function band(xs: number[], ys: number[], y0: number) {
  const curve = xs.slice(1).map((x, i) => {
    const mid = (xs[i] + x) / 2;
    return `C${mid},${ys[i]} ${mid},${ys[i + 1]} ${x},${ys[i + 1]}`;
  });
  return `M${xs[0]},${y0} L${xs[0]},${ys[0]} ${curve.join(" ")} L${xs[xs.length - 1]},${y0} Z`;
}
