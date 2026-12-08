import { expect, test } from "bun:test";
import { TIMEFRAMES } from "../chartConfig";
import { toInterval } from "../provider";
import { RANGE_PRESETS, presetWindow } from "./ranges";

const MAX_BARS = 2000;
const SECONDS: Record<string, number> = { "1m": 60, "5m": 300, "15m": 900, "1h": 3600, "4h": 14_400, "1d": 86_400 };

test("every preset uses a chart timeframe and stays under the bar budget", () => {
  for (const p of RANGE_PRESETS) {
    expect(TIMEFRAMES.some((t) => t.value === p.timeframe)).toBe(true);
    const { from, to } = presetWindow(p, 0);
    const bars = (to - from) / 1000 / SECONDS[toInterval(p.timeframe)!];
    expect(bars).toBeLessThanOrEqual(MAX_BARS);
  }
});

test("presetWindow ends now", () => {
  expect(presetWindow(RANGE_PRESETS[6], 86_400_000)).toEqual({ from: 0, to: 86_400_000 });
});
