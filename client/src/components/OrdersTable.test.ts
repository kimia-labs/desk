import { expect, test } from "bun:test";
import type { Market, OpenOrder, Position } from "@/model";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { sideText } = await import("./OrdersTable");
const { isEditable } = await import("./OrderEditor");
const { useAccount } = await import("@/store/account");

test("a closing order says what it closes, not the opposite side", () => {
  const order = (side: "buy" | "sell", reduceOnly: boolean): OpenOrder => ({
    venue: "phoenix", symbol: "SOL", side, size: 1, status: "open", orderType: "limit", venueOrderId: "1", reduceOnly,
  });
  expect([order("sell", true), order("buy", true), order("sell", false), order("buy", false)].map(sideText)).toEqual(["Close long", "Close short", "Short", "Long"]);
});

test("limits and stop entries can be edited; an exit only when it is the position's whole leg", () => {
  const market = { kind: "perp" } as Market;
  const row = (extra: Partial<OpenOrder>): OpenOrder => ({
    venue: "phoenix", symbol: "SOL", side: "sell", size: 1, status: "open", orderType: "limit", venueOrderId: "1", reduceOnly: false, ...extra,
  });
  expect(isEditable(row({ price: 1 }), market)).toBe(true);
  expect(isEditable(row({ price: 1, status: "pending" }), market)).toBe(false);
  expect(isEditable(row({ price: 1 }), { kind: "prediction" } as Market)).toBe(false);
  expect(isEditable(row({ orderType: "stop_market", triggerPrice: 1 }), market)).toBe(true);

  const sl = row({ orderType: "stop_market", triggerPrice: 1, reduceOnly: true });
  const position = { venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1, stopLoss: 1 } as Position;
  const before = useAccount.getState();
  const show = (openOrders: OpenOrder[]) => useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [{ venue: "phoenix", status: "ok", equityUsd: 0, uPnl: 0, positions: [position], openOrders }] } });
  show([sl]);
  expect(isEditable(sl, market)).toBe(true);
  show([sl, { ...sl, venueOrderId: "2" }]);
  expect(isEditable(sl, market)).toBe(false);
  useAccount.setState(before, true);
});
