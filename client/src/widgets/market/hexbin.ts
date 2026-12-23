import type { Candle } from "@/model";

export const W = 520;
export const H = 250;
const R = 11;
const PAD = 20;
const DX = R * Math.sqrt(3);
const DY = R * 1.5;
/** moves past ±2% an hour share the edge column */
export const MAX_MOVE = 0.02;
const HOUR_S = 3600;

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);
export type Hex = { key: string; x: number; y: number; count: number };

/** Hexagon whose centre is nearest to (x, y). */
function nearest(x: number, y: number) {
  let best = { col: 0, row: 0, d: Infinity };
  for (const row of [Math.floor(y / DY), Math.ceil(y / DY)]) {
    const shift = row % 2 ? DX / 2 : 0;
    const col = Math.round((x - shift) / DX);
    const d = (col * DX + shift - x) ** 2 + (row * DY - y) ** 2;
    if (d < best.d) best = { col, row, d };
  }
  return `${best.col},${best.row}`;
}

/** Counts closed hourly bars per hexagon (x = price move, y = log volume); `latest` = the newest closed bar's hexagon. */
export function moveHexes(candles: Candle[], nowS: number): { cells: Hex[]; max: number; latest: string } | null {
  const bars = candles.filter((b) => b.open > 0 && b.time + HOUR_S <= nowS);
  if (!bars.length) return null;
  const vol = (b: Candle) => Math.log(b.volume + 1);
  // the middle 99%, so one freak bar doesn't squash the rest
  const sorted = bars.map(vol).sort((a, b) => a - b);
  const lo = sorted[Math.floor((sorted.length - 1) * 0.005)];
  const span = sorted[Math.ceil((sorted.length - 1) * 0.995)] - lo || 1;
  const keyOf = (b: Candle) => {
    const move = clamp((b.close / b.open - 1) / MAX_MOVE, -1, 1);
    return nearest(PAD + ((move + 1) / 2) * (W - 2 * PAD), H - PAD - clamp((vol(b) - lo) / span, 0, 1) * (H - 2 * PAD));
  };
  const counts = new Map<string, number>();
  for (const b of bars) counts.set(keyOf(b), (counts.get(keyOf(b)) ?? 0) + 1);
  const cells: Hex[] = [];
  for (let row = 0; row * DY < H; row++) {
    for (let col = 0; col * DX < W; col++) {
      const key = `${col},${row}`;
      cells.push({ key, x: col * DX + (row % 2 ? DX / 2 : 0), y: row * DY, count: counts.get(key) ?? 0 });
    }
  }
  return { cells, max: Math.max(...counts.values()), latest: keyOf(bars.reduce((a, b) => (b.time > a.time ? b : a))) };
}

export const corners = (x: number, y: number) =>
  Array.from({ length: 6 }, (_, i) => `${(x + (R - 1) * Math.sin((i * Math.PI) / 3)).toFixed(1)},${(y + (R - 1) * Math.cos((i * Math.PI) / 3)).toFixed(1)}`).join(" ");
