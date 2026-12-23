import { afterEach, expect, setSystemTime, test } from "bun:test";
import type { RunSummary, StrategyLimits } from "@/gen";
import { limitsOf } from "@/backtest/results/limits";
import { mockBacktests } from "./mockBacktest";
import { mockStrategies as api, pauseMockLive, stopMockLive } from "./mockStrategies";

const limits: StrategyLimits = { maxPositionUsd: 1000, maxDailyLossUsd: 50, maxOrdersPerHour: 10, leverage: 2, stopLossPct: null };
const later = (ms: number) => setSystemTime(new Date(Date.now() + ms));
const message = (p: Promise<unknown>) =>
  p.then(
    () => "worked",
    (e: { message: string }) => e.message,
  );
afterEach(() => setSystemTime());

const finished = (market: string) =>
  new Promise<RunSummary>((resolve) => {
    const spec = { strategy: "sma_cross", markets: [market], interval: "1h", from: 0, to: 360_000, capital: 1000, slippageBps: 2 };
    void mockBacktests.backtestRun(spec, (e) => e.type === "done" && resolve(e.summary));
  });

test("backtest to paper to live, then panic", async () => {
  const run = await finished("pacifica:BTC");
  const paper = await api.strategyPaper(run.id);
  expect(paper).toMatchObject({ mode: "paper", status: "running", bars: 0, liveNeeds: "needs 20 more paper bars" });
  expect(await message(api.strategyGoLive(paper.id, limits))).toContain("not ready for live");

  later(21_000);
  const [ready] = await api.strategyRuns();
  expect(ready.liveNeeds).toBeUndefined();
  expect(ready.closedTrades).toBe(2);
  expect(ready.equity - 1000).toBeCloseTo(ready.pnl, 9);

  const live = await api.strategyGoLive(paper.id, limits);
  expect(live).toMatchObject({ mode: "live", status: "running", limits });
  expect(await message(api.strategyGoLive(paper.id, limits))).toContain("already trades this market");

  pauseMockLive();
  const paused = (await api.strategyRuns()).find((r) => r.id === live.id);
  expect(paused).toMatchObject({ status: "paused", message: "Desk locked" });
  expect((await api.strategyResume(live.id)).message).toBeUndefined();

  later(5_000);
  expect(await stopMockLive()).toBe(1);
  const runs = await api.strategyRuns();
  expect(runs.find((r) => r.id === live.id)).toMatchObject({ status: "stopped", message: "Stopped. Its position is still open." });
  expect(runs.find((r) => r.id === paper.id)?.status).toBe("running");
  expect(await message(api.strategyResume(live.id))).toContain("only a paused");
});

test("spot can't be paper traded", async () => {
  const run = await finished("solana:So11111111111111111111111111111111111111112");
  expect(await message(api.strategyPaper(run.id))).toContain("perps only");
});

test("limits need every field in range; the venue stop is optional", () => {
  const form = { maxPositionUsd: "500", maxDailyLossUsd: "50", leverage: "3", maxOrdersPerHour: "10", stopLossPct: "" };
  expect(limitsOf(form, 10)).toEqual({ maxPositionUsd: 500, maxDailyLossUsd: 50, leverage: 3, maxOrdersPerHour: 10, stopLossPct: null });
  expect(limitsOf({ ...form, stopLossPct: "5" }, 10)?.stopLossPct).toBe(5);
  for (const bad of [{ maxPositionUsd: "" }, { maxDailyLossUsd: "0" }, { leverage: "11" }, { leverage: "" }, { maxOrdersPerHour: "61" }, { stopLossPct: "0" }, { stopLossPct: "." }]) {
    expect(limitsOf({ ...form, ...bad }, 10)).toBeNull();
  }
});
