import { expect, test } from "bun:test";
import type { Position } from "@/model";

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
const { exitNote } = await import("./TpslCell");

const position: Position = { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 20, equityUsd: 20, liqPx: 82 };
const at = (triggerPrice: string, limitPrice: string | null = null) => ({ triggerPrice, limitPrice });

test("an edited exit is checked against the mark and the venue's liquidation price", () => {
  expect(exitNote(position, { stopLoss: at("95") })).toBeNull();
  expect(exitNote(position, { stopLoss: at("80") })).toContain("past the liquidation price");
  expect(exitNote({ ...position, liqPx: undefined }, { stopLoss: at("9.5") })).toBe("Stop loss is 90.5% away from the mark");
  expect(exitNote(position, { takeProfit: at("1100") })).toBe("Take profit is 1,000.0% away from the mark");
});
