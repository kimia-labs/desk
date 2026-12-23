import { expect, test } from "bun:test";
import type { Book, Market } from "@/model";
import type { DomOrder } from "./actions";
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
const { controlActions } = await import("./controlActions");

test("Best bid / ask and market orders use the live, ungrouped book", () => {
  const market = { id: "phoenix:SOL", venue: "phoenix", symbol: "SOL", name: "SOL-PERP" } as Market;
  const book: Book = { bids: [{ price: 198.53, size: 1, venue: "phoenix" }], asks: [{ price: 198.57, size: 1, venue: "phoenix" }], updatedAt: 0 };
  const placed: [number | undefined, number][] = [];
  const trader = { place: (o: DomOrder, reference: number) => void placed.push([o.price, reference]), run: async () => {} };
  const actions = controlActions({ market, trader, confirm: () => {}, size: 1, flags: { post: false, reduce: false }, book, orders: [] });
  actions.bestBid();
  actions.bestAsk();
  actions.mktBuy();
  expect(placed).toEqual([[198.53, 198.53], [198.57, 198.57], [undefined, 198.57]]);
});
