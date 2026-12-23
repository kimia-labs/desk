import { beforeAll, expect, test } from "bun:test";
import type { Position } from "@/model";

let exits: typeof import("./exits");
beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  exits = await import("./exits");
});

const market = { lot: 0.01, tick: 0.1, decimals: 1 };
const long = { venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1.07, entry: 100, mark: 100 } as Position;
const t = (price: string, pct: string) => ({ price, pct });

test("targets become reduce-only limits that never exceed the position", () => {
  const orders = exits.targetOrders(long, [t("110", "50"), t("120", "30"), t("130.04", "20")], market)!;
  expect(orders.map((o) => o.size.value)).toEqual(["0.53", "0.32", "0.21"]);
  expect(orders.every((o) => o.reduceOnly && o.side === "sell")).toBe(true);
  expect(orders[2].kind).toEqual({ type: "limit", price: "130", tif: "gtc" });
});

test("bad targets are refused", () => {
  const error = (p: Position, ...targets: ReturnType<typeof t>[]) => exits.targetsError(p, targets, market);
  expect(error(long, t("110", "60"), t("120", "50"))).toContain("100%");
  expect(error(long, t("99", "50"))).toContain("above");
  expect(error({ ...long, side: "short" }, t("101", "50"))).toContain("below");
  expect(error(long, t("110", "0.5"))).toContain("lot");
  expect(error(long, t("110", "100"))).toBeNull();
});
