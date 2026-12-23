import { expect, test } from "bun:test";
import { TIMEFRAMES } from "../chartConfig";
import { timeframeMs } from "../timeframes";
import { RANGE_PRESETS, presetWindow } from "./ranges";

const MAX_BARS = 2000;

test("every preset uses a chart timeframe and stays under the bar budget", () => {
  for (const p of RANGE_PRESETS) {
    expect(TIMEFRAMES.some((t) => t.value === p.timeframe)).toBe(true);
    const { from, to } = presetWindow(p, 0);
    const bars = (to - from) / timeframeMs(p.timeframe)!;
    expect(bars).toBeLessThanOrEqual(MAX_BARS);
  }
});

test("presetWindow ends now", () => {
  expect(presetWindow(RANGE_PRESETS[6], 86_400_000)).toEqual({ from: 0, to: 86_400_000 });
});
