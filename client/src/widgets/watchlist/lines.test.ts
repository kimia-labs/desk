import { expect, test } from "bun:test";
import type { Candle } from "@/model";
import { compareLines, smoothPath, thin } from "./lines";

const candles = (...closes: number[]) => closes.map((close, i) => ({ time: i * 3600, close }) as Candle);

test("lines start at 0%, best first; markets without history are left out", () => {
  const lines = compareLines([
    { id: "a", label: "A", candles: candles(100, 90) },
    { id: "b", label: "B", candles: candles(2, 3) },
    { id: "c", label: "C", candles: candles(5) },
  ]);
  expect(lines.map((l) => l.label)).toEqual(["B", "A"]);
  expect(lines[0].points[0].change).toBe(0);
  expect(lines[1].last).toBeCloseTo(-0.1);
});

test("thinning keeps the first and the newest point", () => {
  expect(thin([0, 1, 2, 3, 4, 5], 4)).toEqual([0, 1, 5]);
  expect(thin([0, 1], 4)).toEqual([0, 1]);
});

test("the path starts and ends on real points", () => {
  const p = smoothPath([{ x: 0, y: 5 }, { x: 10, y: 0 }, { x: 20, y: 7 }]);
  expect(p.startsWith("M0,5")).toBe(true);
  expect(p.endsWith("L20,7")).toBe(true);
});
