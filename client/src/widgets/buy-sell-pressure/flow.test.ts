import { expect, test } from "bun:test";
import type { PoolWindow } from "@/model";
import { band, flow } from "./flow";

test("hourly pace, longest window first", () => {
  const w = (window: string, buyUsd: number) => ({ window, buyUsd, sellUsd: 0 }) as PoolWindow;
  expect(flow([w("m30", 50), w("h24", 2400)]).map((f) => [f.window, f.buy])).toEqual([["h24", 100], ["m30", 100]]);
});

test("band starts and ends on the centre line", () => {
  expect(band([0, 10], [2, 4], 5)).toBe("M0,5 L0,2 C5,2 5,4 10,4 L10,5 Z");
});
