import { expect, test } from "bun:test";
import type { Candle } from "@/model";
import { moveHexes } from "./hexbin";

const bar = (hour: number, close: number, volume: number): Candle => ({ time: hour * 3600, open: 100, high: 101, low: 99, close, volume });

test("every closed bar lands in a drawn hexagon; the forming bar is left out", () => {
  const bars = Array.from({ length: 50 }, (_, i) => bar(i, 90 + i * 0.4, i * i * 10));
  const r = moveHexes([...bars, bar(50, 100, 1)], 50 * 3600 + 60)!;
  expect(r.cells.reduce((n, c) => n + c.count, 0)).toBe(50);
  expect(r.cells.find((c) => c.key === r.latest)!.x).toBeGreaterThan(400); // +9.6%: right edge
});

test("no closed bars: nothing to draw; equal volumes don't divide by zero", () => {
  expect(moveHexes([bar(0, 100, 1)], 60)).toBeNull();
  expect(moveHexes([bar(0, 100, 1), bar(1, 100, 1)], 7200)!.max).toBe(2);
});
