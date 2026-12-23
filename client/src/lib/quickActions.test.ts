import { expect, test } from "bun:test";
import type { Desk, OpenOrder, Position, VenueAccount } from "@/model";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { breakevenStop, newestOrder, noteSeen } = await import("./quickActions");

const order = (id: string, createdAt?: number): OpenOrder => ({ venue: "phoenix", symbol: "SOL", side: "buy", price: 1, size: 1, status: "open", orderType: "limit", venueOrderId: id, reduceOnly: false, createdAt });
const desk = (openOrders: OpenOrder[], status: VenueAccount["status"] = "ok"): Desk => ({ totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "phoenix", status, equityUsd: 0, uPnl: 0, positions: [], openOrders }] });
const none = noteSeen({ venues: new Set(), orders: new Map() }, null, 0);

test("the last order: by the venue's time, else by when it showed up", () => {
  expect(newestOrder([], none)).toBeNull();
  expect(newestOrder([order("a", 5), order("b", 9), order("c", 7)], none)).toMatchObject({ venueOrderId: "b" });
  const [a, b, c] = [order("a"), order("b"), order("c")];
  const first = noteSeen(none, desk([a, b]), 100);
  // both were there at the start: never guess which to cancel
  expect(newestOrder([a, b], first)).toBe("unclear");
  expect(newestOrder([a], first)).toBe(a);
  expect(newestOrder([a, c, b], noteSeen(first, desk([a, c, b]), 200))).toBe(c);
  // a venue that was down at first shows old orders later: they aren't new
  const down = noteSeen(none, desk([], "error" as VenueAccount["status"]), 100);
  expect(newestOrder([a, b], noteSeen(down, desk([a, b]), 200))).toBe("unclear");
});

test("breakeven stop: at entry, refused at a loss or when the stop is better already", () => {
  const market = { tick: 0.1, decimals: 1 };
  const p = { venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 110 } as Position;
  expect(breakevenStop(p, 110, market)).toEqual({ trigger: "100" });
  // off the tick: the side that doesn't lose
  expect(breakevenStop({ ...p, entry: 100.04 }, 110, market)).toEqual({ trigger: "100.1" });
  expect(breakevenStop({ ...p, side: "short", entry: 100.04 }, 90, market)).toEqual({ trigger: "100" });
  for (const mark of [100, 99]) expect(breakevenStop(p, mark, market)).toEqual({ error: expect.stringContaining("at once") });
  expect(breakevenStop({ ...p, side: "short" }, 101, market)).toEqual({ error: expect.stringContaining("at once") });
  expect(breakevenStop({ ...p, stopLoss: 105 }, 110, market)).toEqual({ error: "The stop is already at entry or better" });
  expect(breakevenStop({ ...p, stopLoss: 95 }, 110, market)).toEqual({ trigger: "100" });
});
