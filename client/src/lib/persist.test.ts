import { expect, test } from "bun:test";

(globalThis as { window?: unknown }).window ??= globalThis;
(globalThis as { localStorage?: unknown }).localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} };
const { createEchoes, keepSame } = await import("./persist");

test("another window's save is taken over, our own echo is not", () => {
  const e = createEchoes();
  e.wrote("boards", "a");
  expect(e.isForeign("boards", "a")).toBe(false);
  expect(e.isForeign("boards", "b")).toBe(true);
  expect(e.isForeign("settings", "a")).toBe(true);
});

test("a save of ours still on its way wins over one that came before it", () => {
  const e = createEchoes();
  e.wrote("boards", "a");
  e.wrote("boards", "b");
  expect(e.isForeign("boards", "theirs")).toBe(false);
  // an echo that was missed must not block the ones after it
  expect(e.isForeign("boards", "b")).toBe(false);
  expect(e.isForeign("boards", "theirs")).toBe(true);
  e.wrote("boards", "c");
  e.failed("boards", "c");
  expect(e.isForeign("boards", "later")).toBe(true);
});

test("what didn't change stays the same object", () => {
  const prev = { widgets: [{ id: "1", config: { a: 1 } }, { id: "2", config: { a: 1 } }], n: 1 };
  const next = keepSame(prev, { widgets: [{ id: "1", config: { a: 1 } }, { id: "2", config: { a: 2 } }], n: 1 });
  expect(next.widgets[0]).toBe(prev.widgets[0]);
  expect(next.widgets[1]).toEqual({ id: "2", config: { a: 2 } });
  expect(keepSame(prev, structuredClone(prev))).toBe(prev);
  expect(keepSame([1, 2], [1])).toEqual([1]);
});
