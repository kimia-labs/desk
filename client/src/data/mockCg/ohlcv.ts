import type { Candle } from "@/model";
import type { DataSource, Interval } from "../source";
import { POOLS, addr } from "./tokens";

const STEP: Record<Interval, number> = { "1s": 1, "1m": 60, "3m": 180, "5m": 300, "15m": 900, "30m": 1800, "1h": 3600, "4h": 14_400, "1d": 86_400 };
const MAX_BARS = 1_000;

/** Deterministic walk ending near the pool's price, so reloads draw the same chart. */
function walk(price: number, interval: Interval, from: number, to: number): Candle[] {
  const step = STEP[interval];
  const start = Math.max(Math.ceil(from / step), Math.floor(to / step) - MAX_BARS + 1) * step;
  const out: Candle[] = [];
  for (let t = start; t <= to; t += step) {
    const wave = Math.sin(t / (step * 17)) * 0.04 + Math.sin(t / (step * 5)) * 0.01;
    const open = price * (1 + wave);
    const close = price * (1 + wave + Math.sin(t / step) * 0.005);
    out.push({ time: t, open, high: Math.max(open, close) * 1.003, low: Math.min(open, close) * 0.997, close, volume: 1_000 + (t % 7_919) });
  }
  return out;
}

export const ohlcv: Pick<DataSource, "poolCandles" | "cohort"> = {
  poolCandles: async (pool, interval, from, to) => walk(POOLS.find((p) => p.address === pool)?.priceUsd ?? 1, interval, from, to),
  cohort: async (from, to) => ({
    recordedSince: from - 86_400,
    pools: [
      { mint: addr("MockPumpMint"), curvePool: addr("PumpCurvePoo"), pool: addr("PumpSwapPoo"), dex: "pumpswap", createdAt: from, graduatedAt: from + 7_200 },
      { mint: addr("DeadPumpMint"), curvePool: addr("DeadCurvePoo"), pool: addr("DeadCurvePoo"), dex: "pump-fun", createdAt: Math.min(from + 600, to) },
    ],
  }),
};
