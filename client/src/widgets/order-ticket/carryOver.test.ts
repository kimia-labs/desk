import { expect, test } from "bun:test";
import type { Market } from "@/model";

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
const { carryOver } = await import("./carryOver");
const { DEFAULT_DRAFT } = await import("./orderTypes");

const perp = (venue: Market["venue"], symbol: string) => ({ id: `${venue}:${symbol}`, venue, symbol, kind: "perp" }) as Market;
const typed = {
  sizeInput: "10",
  unit: "base" as const,
  draft: { ...DEFAULT_DRAFT, trigger: "150", stopLimit: "149", priceA: "140", priceB: "130", minutes: "30" },
  tpsl: { open: true, tp: { mode: "price" as const, trigger: "180", limit: "" }, sl: { mode: "pct" as const, trigger: "5", limit: "120" } },
};

test("another coin: 10 SOL doesn't become 10 BTC, and no price follows", () => {
  const next = carryOver(perp("phoenix", "SOL"), perp("phoenix", "BTC"), typed);
  expect(next.sizeInput).toBe("");
  expect(next.draft).toMatchObject({ trigger: "", stopLimit: "", priceA: "", priceB: "", minutes: "30" });
  expect(next.tpsl).toEqual({ open: true, tp: { mode: "price", trigger: "", limit: "" }, sl: { mode: "pct", trigger: "5", limit: "" } });
});

test("a USD size means the same on every coin", () => {
  expect(carryOver(perp("phoenix", "SOL"), perp("pacifica", "BTC"), { ...typed, unit: "usd" }).sizeInput).toBe("10");
});

test("the same coin on another venue keeps the inputs, its thousand-unit twin doesn't", () => {
  expect(carryOver(perp("phoenix", "SOL"), perp("pacifica", "SOL"), typed)).toBe(typed);
  expect(carryOver(perp("phoenix", "GOLD"), perp("pacifica", "XAU"), typed)).toBe(typed);
  expect(carryOver(perp("phoenix", "BONK"), perp("pacifica", "kBONK"), typed).sizeInput).toBe("");
});
