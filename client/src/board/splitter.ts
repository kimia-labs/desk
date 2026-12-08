import type { GridItem } from "@/store/boards";

type Sized = GridItem & { minW?: number; minH?: number };

const MIN_SPAN = 1;

const spansOverlap = (aStart: number, aSize: number, bStart: number, bSize: number) =>
  aStart < bStart + bSize && bStart < aStart + aSize;

/**
 * RGL shoves a resizing item down when its new edge hits a neighbour. A real resize keeps the
 * top edge unless the height changes (north handle), so a moved top with the same height is
 * that shove: put it back and let the splitter shrink the neighbour instead.
 */
export function undoCollisionPush<T extends GridItem>(home: GridItem, resized: T): T {
  const isShoved = resized.y !== home.y && resized.h === home.h;
  return isShoved ? { ...resized, y: home.y } : resized;
}

/**
 * Shared splitter: a neighbour touching the edge a widget is resized on follows that edge
 * (shrinks as the widget grows, grows as it shrinks). A neighbour that would drop below its
 * min size stays put, and the board's push-down resolves the overlap instead.
 */
export function followResizedEdge<T extends Sized>(home: GridItem, resized: GridItem, neighbour: T): T {
  const sharesRows = spansOverlap(home.y, home.h, neighbour.y, neighbour.h);
  const sharesCols = spansOverlap(home.x, home.w, neighbour.x, neighbour.w);
  const right = resized.x + resized.w;
  const bottom = resized.y + resized.h;

  if (sharesRows && neighbour.x === home.x + home.w) {
    return withinMin(neighbour, { x: right, w: neighbour.x + neighbour.w - right });
  }
  if (sharesRows && neighbour.x + neighbour.w === home.x) return withinMin(neighbour, { w: resized.x - neighbour.x });
  if (sharesCols && neighbour.y === home.y + home.h) {
    return withinMin(neighbour, { y: bottom, h: neighbour.y + neighbour.h - bottom });
  }
  if (sharesCols && neighbour.y + neighbour.h === home.y) return withinMin(neighbour, { h: resized.y - neighbour.y });
  return neighbour;
}

function withinMin<T extends Sized>(item: T, patch: Partial<GridItem>): T {
  const next = { ...item, ...patch };
  const isBigEnough = next.w >= (item.minW ?? MIN_SPAN) && next.h >= (item.minH ?? MIN_SPAN);
  return isBigEnough ? next : item;
}
