const DAY_MS = 86_400_000;

/** Range chips: each picks a timeframe that frames the window in a few hundred bars. */
export const RANGE_PRESETS = [
  { label: "5y", days: 1826, timeframe: "D" },
  { label: "1y", days: 365, timeframe: "D" },
  { label: "6m", days: 182, timeframe: "D" },
  { label: "3m", days: 91, timeframe: "240" },
  { label: "1m", days: 30, timeframe: "60" },
  { label: "5d", days: 5, timeframe: "15" },
  { label: "1d", days: 1, timeframe: "5" },
] as const;

export type RangePreset = (typeof RANGE_PRESETS)[number];

/** Epoch-ms window ending now. */
export const presetWindow = (preset: RangePreset, now: number) => ({ from: now - preset.days * DAY_MS, to: now });
