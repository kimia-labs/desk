import type { GridItem } from "@/store/boards";

const overlaps = (a: GridItem, b: GridItem) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

/** Slides every widget up into free space (top-down), keeping its column. Used after a removal. */
export function compactUp(layout: GridItem[]): GridItem[] {
  const placed: GridItem[] = [];
  for (const item of [...layout].sort((a, b) => a.y - b.y || a.x - b.x)) {
    const next = { ...item };
    while (next.y > 0 && !placed.some((p) => overlaps(p, { ...next, y: next.y - 1 }))) next.y -= 1;
    placed.push(next);
  }
  return layout.map((l) => placed.find((p) => p.i === l.i)!);
}

export const BOARD_COLS = 12;

const bottomOf = (layout: GridItem[]) => layout.reduce((max, l) => Math.max(max, l.y + l.h), 0);

/** First spot that fits w×h, scanning rows top-down then columns left-right; the bottom when no gap fits. */
export function findFreeSlot(layout: GridItem[], w: number, h: number, cols = BOARD_COLS): { x: number; y: number } {
  const width = Math.min(w, cols);
  const bottom = bottomOf(layout);
  for (let y = 0; y < bottom; y++) {
    for (let x = 0; x + width <= cols; x++) {
      const candidate = { i: "", x, y, w: width, h };
      if (!layout.some((l) => overlaps(l, candidate))) return { x, y };
    }
  }
  return { x: 0, y: bottom };
}

/** Drops empty rows above the top widget (free placement never pulls widgets up, so they'd stay). */
export function trimTopGap(layout: GridItem[]): GridItem[] {
  const topRow = Math.min(...layout.map((l) => l.y));
  if (!Number.isFinite(topRow) || topRow === 0) return layout;
  return layout.map((l) => ({ ...l, y: l.y - topRow }));
}

/** Row height that makes `rows` fill the board; below `min` the board scrolls instead. 1px spare: RGL rounds each widget to whole pixels. */
export function fitRowHeight(boardHeight: number, rows: number, margin: number, min: number): number {
  return Math.max(min, (boardHeight - 1 + margin) / rows - margin);
}
