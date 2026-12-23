export type Tile<T> = { row: T; x: number; y: number; w: number; h: number };
const MAX_TILES = 60;

/** Tile area for a volume: √volume, else BTC and ETH fill the box. */
export const tileSize = (volume = 0) => Math.sqrt(volume);

/** Squarified treemap, biggest first; rows of size 0 are left out. */
export function treemap<T>(rows: T[], size: (row: T) => number, width: number, height: number): Tile<T>[] {
  const shown = rows.filter((r) => size(r) > 0).sort((a, b) => size(b) - size(a)).slice(0, MAX_TILES);
  if (!shown.length || width <= 0 || height <= 0) return [];
  const scale = (width * height) / shown.reduce((n, r) => n + size(r), 0);
  const left = shown.map((row) => ({ row, area: size(row) * scale }));
  const sum = (strip: typeof left) => strip.reduce((n, t) => n + t.area, 0);
  const tiles: Tile<T>[] = [];
  let [x, y, w, h] = [0, 0, width, height];
  while (left.length) {
    const side = Math.min(w, h);
    // worst aspect ratio in a strip laid along the short side
    const worst = (strip: typeof left) => {
      const s = sum(strip);
      return Math.max(...strip.map(({ area }) => Math.max((side * side * area) / (s * s), (s * s) / (side * side * area))));
    };
    const strip = [left.shift()!];
    while (left.length && worst([...strip, left[0]]) <= worst(strip)) strip.push(left.shift()!);
    const depth = sum(strip) / side;
    const alongY = w >= h;
    let at = 0;
    for (const { row, area } of strip) {
      const len = area / depth;
      tiles.push(alongY ? { row, x, y: y + at, w: depth, h: len } : { row, x: x + at, y, w: len, h: depth });
      at += len;
    }
    if (alongY) [x, w] = [x + depth, w - depth];
    else [y, h] = [y + depth, h - depth];
  }
  return tiles;
}
