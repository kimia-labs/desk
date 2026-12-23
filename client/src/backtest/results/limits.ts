import type { StrategyLimits } from "@/gen";

export type LimitsForm = Record<"maxPositionUsd" | "maxDailyLossUsd" | "leverage" | "maxOrdersPerHour" | "stopLossPct", string>;

/** The venue stop is on: it is all that protects a position while the strategy is paused. */
export const defaultLimits = (capital: number): LimitsForm => ({
  maxPositionUsd: String(capital),
  maxDailyLossUsd: String(Math.max(1, Math.round(capital * 0.05))),
  leverage: "1",
  maxOrdersPerHour: "10",
  stopLossPct: "5",
});

const within = (x: number, min: number, max: number) => x >= min && x <= max; // false for NaN

/** The form as limits; null while a field is missing or out of range. Same ranges as Rust. */
export function limitsOf(f: LimitsForm, maxLeverage: number): StrategyLimits | null {
  const [maxPositionUsd, maxDailyLossUsd, leverage, maxOrdersPerHour] = [f.maxPositionUsd, f.maxDailyLossUsd, f.leverage, f.maxOrdersPerHour].map(Number);
  const stopLossPct = f.stopLossPct === "" ? null : Number(f.stopLossPct);
  const ok =
    maxPositionUsd >= 1 &&
    maxDailyLossUsd >= 1 &&
    within(leverage, 1, maxLeverage) &&
    within(maxOrdersPerHour, 1, 60) &&
    (stopLossPct === null || within(stopLossPct, 0.1, 50));
  return ok ? { maxPositionUsd, maxDailyLossUsd, leverage, maxOrdersPerHour, stopLossPct } : null;
}
