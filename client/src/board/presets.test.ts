import { expect, test } from "bun:test";
import type { GridItem } from "@/store/boards";

// stores persist via window/localStorage at import time
globalThis.window ??= globalThis as never;
globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
const { PRESETS, PRESET_LAYOUTS, createPresetBoard } = await import("@/board/presets");
const { REGISTRY } = await import("@/widgets/registry");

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
