import { expect, test } from "bun:test";
import type { Position } from "@/model";
import { crossings, watchRows } from "./watch";

const position = (extra: Partial<Position>): Position => ({
  venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 10, equityUsd: 10, ...extra,
});

test("watchRows sorts perps by distance, skips missing liq and predictions", () => {
  const far = position({ symbol: "BTC", liqPx: 50 });
  const near = position({ symbol: "ETH", side: "short", liqPx: 110 });
  const mid = position({ venue: "pacifica", symbol: "SOL", liqPx: 80 });
  const rows = watchRows([far, position({ symbol: "JUP" }), near, position({ kind: "prediction", liqPx: 99 }), mid]);
  expect(rows.map((r) => [r.key, r.distance])).toEqual([
    ["phoenix:ETH:short", 0.1],
    ["pacifica:SOL:long", 0.2],
    ["phoenix:BTC:long", 0.5],
  ]);
});

test("crossings fire once below warn, re-arm only above warn + 2%", () => {
  const at = (liqPx: number) => watchRows([position({ liqPx })]);
  const step = (liqPx: number, alerted: ReadonlySet<string>) => crossings(at(liqPx), alerted);

  let s = step(80, new Set()); // 20% away
  expect(s.fire).toEqual([]);
  s = step(86, s.alerted); // 14%: crosses 15%
  expect(s.fire.map((r) => r.key)).toEqual(["phoenix:SOL:long"]);
  s = step(90, s.alerted); // 10%: still below, no repeat
  expect(s.fire).toEqual([]);
  s = step(84, s.alerted); // 16%: above warn, inside hysteresis band
  expect(s.fire).toEqual([]);
  s = step(86, s.alerted); // back below: still disarmed
  expect(s.fire).toEqual([]);
  s = step(82, s.alerted); // 18%: re-armed
  expect(s.fire).toEqual([]);
  s = step(86, s.alerted);
  expect(s.fire).toHaveLength(1);
});

test("closed positions drop their state", () => {
  const near = watchRows([position({ liqPx: 90 })]);
  const s = crossings(near, new Set());
  expect(s.fire).toHaveLength(1);
  expect(crossings([], s.alerted).alerted.size).toBe(0);
});
