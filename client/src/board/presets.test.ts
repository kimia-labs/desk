import { expect, test } from "bun:test";
import type { GridItem } from "@/store/boards";

// stores persist via window/localStorage at import time
globalThis.window ??= globalThis as never;
globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
const { PRESETS, PRESET_LAYOUTS, TRADE_ROWS, createPresetBoard, seedFirstBoard } = await import("@/board/presets");
const { REGISTRY } = await import("@/widgets/registry");
const { createDefaultBoard, duplicateBoard } = await import("@/board/defaultBoard");
const { fitRowHeight } = await import("@/store/boardLayout");
const { useBoards } = await import("@/store/boards");

const overlaps = (a: GridItem, b: GridItem) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

test("every preset type exists in REGISTRY", () => {
  for (const name of PRESETS) for (const { type } of PRESET_LAYOUTS[name]) expect(REGISTRY[type]).toBeDefined();
});

test.each([...PRESETS])("%s creates without overlap, built widgets only", (name) => {
  const board = createPresetBoard(name);
  expect(board.name).toBe(name);
  expect(board.widgets.length).toBe(board.layout.length);
  expect(board.widgets.every((w) => !REGISTRY[w.type]?.placeholder)).toBe(true);
  board.layout.forEach((a, n) => {
    expect(a.x + a.w).toBeLessThanOrEqual(12);
    for (const b of board.layout.slice(n + 1)) expect(overlaps(a, b)).toBe(false);
  });
});

test("unbuilt widgets are skipped", () => {
  const built = { ...REGISTRY, "token-safety": undefined, holders: { ...REGISTRY.holders!, placeholder: true as const } };
  const board = createPresetBoard("Token", built);
  const types = board.widgets.map((w) => w.type);
  expect(types).not.toContain("token-safety");
  expect(types).not.toContain("holders");
  expect(types).toContain("chart");
});

// window height minus top nav (56), board bottom gap (8) and board padding (16)
const boardHeight = (windowHeight: number) => windowHeight - 80;
const MARGIN = 8;

test("Trade fits one screen from the minimum window up, widgets no smaller than their minimum", () => {
  const { widgets, layout, fitRows } = createPresetBoard("Trade");
  expect(widgets.map((w) => w.type)).toEqual(["chart", "orderbook", "order-ticket", "positions"]);
  expect(Math.max(...layout.map((l) => l.y + l.h))).toBe(TRADE_ROWS);
  expect(fitRows).toBe(TRADE_ROWS);
  layout.forEach((l, i) => {
    const min = REGISTRY[widgets[i].type]?.minSize;
    expect(l.w).toBeGreaterThanOrEqual(min?.w ?? 0);
    expect(l.h).toBeGreaterThanOrEqual(min?.h ?? 0);
  });
  for (const windowHeight of [700, 717, 900, 1200]) {
    const row = fitRowHeight(boardHeight(windowHeight), TRADE_ROWS, MARGIN, 28);
    expect(row).toBeGreaterThan(32);
    // RGL rounds each widget's top and height
    for (const { y, h } of layout)
      expect(Math.round((row + MARGIN) * y) + Math.round(row * h + (h - 1) * MARGIN)).toBeLessThanOrEqual(boardHeight(windowHeight));
  }
});

test("rows never shrink below the minimum height", () => {
  expect(fitRowHeight(100, TRADE_ROWS, MARGIN, 28)).toBe(28);
});

test("a copy of a one-screen board stays one screen; other boards keep fixed rows", () => {
  expect(duplicateBoard(createPresetBoard("Trade"), "copy").fitRows).toBe(TRADE_ROWS);
  expect(createPresetBoard("Token").fitRows).toBeUndefined();
});

test("new users start on Trade; saved boards are untouched", () => {
  const before = useBoards.getState();
  useBoards.setState({ boards: [], activeBoardId: null });
  seedFirstBoard();
  expect(useBoards.getState().boards.map((b) => b.name)).toEqual(["Trade"]);

  const saved = [createDefaultBoard("Mine")];
  useBoards.setState({ boards: saved, activeBoardId: saved[0].id });
  seedFirstBoard();
  expect(useBoards.getState().boards).toBe(saved);
  useBoards.setState(before);
});
