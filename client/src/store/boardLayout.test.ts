import { expect, test } from "bun:test";
import { findFreeSlot, trimTopGap } from "@/store/boardLayout";
import type { GridItem } from "@/store/boards";

const overlaps = (a: GridItem, b: GridItem) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

test("findFreeSlot puts the first widget top-left on an empty board", () => {
  expect(findFreeSlot([], 4, 10)).toEqual({ x: 0, y: 0 });
});

test("findFreeSlot fills a right-side gap before starting a new row", () => {
  const layout = [{ i: "a", x: 0, y: 0, w: 8, h: 10 }];
  expect(findFreeSlot(layout, 4, 10)).toEqual({ x: 8, y: 0 });
});

test("findFreeSlot lands at the bottom when no gap fits", () => {
  const layout = [
    { i: "a", x: 0, y: 0, w: 10, h: 10 },
    { i: "b", x: 0, y: 10, w: 12, h: 4 },
  ];
  expect(findFreeSlot(layout, 4, 10)).toEqual({ x: 0, y: 14 });
});

test("findFreeSlot: several adds in a row never overlap", () => {
  const layout: GridItem[] = [{ i: "a", x: 0, y: 0, w: 5, h: 6 }];
  for (const [n, size] of [[4, 8], [3, 4], [6, 6], [12, 3], [2, 9]].entries()) {
    const [w, h] = size;
    const item = { i: `n${n}`, ...findFreeSlot(layout, w, h), w, h };
    expect(layout.some((l) => overlaps(l, item))).toBe(false);
    layout.push(item);
  }
});

test("trimTopGap shifts every widget up by the empty rows above the first one", () => {
  const layout = [
    { i: "a", x: 0, y: 2, w: 6, h: 10 },
    { i: "b", x: 6, y: 5, w: 6, h: 4 },
  ];
  expect(trimTopGap(layout).map((l) => l.y)).toEqual([0, 3]);
});

test("trimTopGap leaves a layout that already starts at row 0, and an empty one", () => {
  const layout = [{ i: "a", x: 0, y: 0, w: 6, h: 10 }];
  expect(trimTopGap(layout)).toBe(layout);
  expect(trimTopGap([])).toEqual([]);
});
