import { expect, test } from "bun:test";
import type { LinkColor, WidgetInstance, WidgetType } from "@/store/boards";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  requestAnimationFrame: (f: () => void) => setTimeout(f, 0),
  cancelAnimationFrame: clearTimeout,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { linkFor, openMarket, ticketFor } = await import("./openMarket");
const { useBoards } = await import("@/store/boards");

const widget = (type: WidgetType, link: LinkColor, id: string = type): WidgetInstance => ({ id, type, link, config: {} });

test("a position opens on the widget's own colour, else where the ticket or chart is", () => {
  const board = [widget("chart", "blue"), widget("order-ticket", "red")];
  expect(linkFor("green", board)).toBe("green");
  expect(linkFor("none", board)).toBe("red");
  expect(linkFor("none", board.slice(0, 1))).toBe("blue");
  expect(linkFor("none", [widget("chart", "none")])).toBeNull();
});

test("add goes to the ticket of the widget's colour, else the first one", () => {
  const board = [widget("order-ticket", "red", "a"), widget("order-ticket", "blue", "b")];
  expect(ticketFor("blue", board)?.id).toBe("b");
  expect(ticketFor("none", board)?.id).toBe("a");
  expect(ticketFor("none", [])).toBeUndefined();
});

test("opening a position moves the linked widgets to its market and venue", () => {
  const before = useBoards.getState();
  useBoards.setState({ boards: [{ id: "x", name: "x", widgets: [widget("chart", "blue")], layout: [] }], activeBoardId: "x" });
  openMarket({ venue: "hyperliquid", symbol: "ETH" } as never, "none");
  expect(useBoards.getState().linkGroups.blue).toEqual({ symbol: "ETH", venue: "hyperliquid" });
  useBoards.setState(before, true);
});
