import { afterAll, expect, test } from "bun:test";

(globalThis as { window?: unknown }).window ??= globalThis;
(globalThis as { localStorage?: unknown }).localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} };
const { hear, RELAY_MAX_AGE_MS } = await import("./windowSync");
const { useUi } = await import("@/store/ui");
const { openWidgets, useBoards } = await import("@/store/boards");

const [ui, boards] = [useUi.getState(), useBoards.getState()];
afterAll(() => {
  useUi.setState(ui, true);
  useBoards.setState(boards, true);
});

test("a ticket order from another window counts only while it is fresh", async () => {
  useUi.setState({ ticketIntent: null });
  const intent = { link: "red" as const, presetOrder: 0, nonce: Date.now() - RELAY_MAX_AGE_MS - 500 };
  await hear({ kind: "intent", intent });
  expect(useUi.getState().ticketIntent).toBeNull();
  const fresh = { ...intent, nonce: Date.now() };
  await hear({ kind: "intent", intent: fresh });
  expect(useUi.getState().ticketIntent).toEqual(fresh);
});

test("a popped-out widget leaves its board, still counts as open, and goes back to its spot", () => {
  const widget = { id: "chart-1", type: "chart" as const, link: "red" as const, config: {} };
  const item = { i: "chart-1", x: 0, y: 0, w: 8, h: 12 };
  const board = { id: "b", name: "b", widgets: [widget], layout: [item] };
  useBoards.setState({ boards: [board], activeBoardId: "b", popped: [] });
  const s = () => useBoards.getState();
  s().popOut("chart-1");
  expect(s().boards[0].widgets).toEqual([]);
  expect(openWidgets(s()).map((w) => w.id)).toEqual(["chart-1"]);
  s().updateWidget("chart-1", { link: "blue" });
  s().setPoppedFrame("chart-1", { x: 1, y: 2, w: 3, h: 4 });
  expect(s().popped[0].frame).toEqual({ x: 1, y: 2, w: 3, h: 4 });
  s().putBack("chart-1");
  s().putBack("chart-1");
  expect(s().popped).toEqual([]);
  expect(s().boards[0]).toEqual({ ...board, widgets: [{ ...widget, link: "blue" }] });
});

test("with its own board gone it goes to the open one; with none it stays popped out", () => {
  const widget = { id: "dom-1", type: "dom" as const, link: "none" as const, config: {} };
  const popped = [{ widget, item: { i: "dom-1", x: 0, y: 0, w: 3, h: 9 }, boardId: "gone" }];
  useBoards.setState({ boards: [], activeBoardId: null, popped });
  useBoards.getState().putBack("dom-1");
  expect(useBoards.getState().popped).toEqual(popped);
  useBoards.setState({ boards: [{ id: "b", name: "b", widgets: [], layout: [] }], activeBoardId: "b" });
  useBoards.getState().putBack("dom-1");
  expect(useBoards.getState().boards[0].widgets).toEqual([widget]);
});
