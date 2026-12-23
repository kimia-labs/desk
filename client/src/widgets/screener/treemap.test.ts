import { expect, test } from "bun:test";
import type { Row } from "./rows";
import { tileSize, treemap } from "./treemap";

const size = (r: Row) => tileSize(r.ticker?.volume24h);

const row = (symbol: string, volume24h?: number) => ({ market: { id: symbol, symbol }, ticker: { volume24h } }) as Row;

test("tiles fill the box, stay inside it, and area follows √volume", () => {
  const t = treemap([row("B", 100), row("A", 400), row("C", 25), row("none"), row("zero", 0)], size, 300, 200);
  expect(t.map((x) => x.row.market.symbol)).toEqual(["A", "B", "C"]);
  expect(t.reduce((n, x) => n + x.w * x.h, 0)).toBeCloseTo(60_000);
  expect((t[0].w * t[0].h) / (t[1].w * t[1].h)).toBeCloseTo(2);
  for (const x of t) {
    expect(x.x + x.w).toBeLessThanOrEqual(300.001);
    expect(x.y + x.h).toBeLessThanOrEqual(200.001);
  }
});

test("nothing to size by: no tiles", () => {
  expect(treemap([row("A")], size, 300, 200)).toEqual([]);
  expect(treemap([row("A", 1)], size, 0, 0)).toEqual([]);
});
