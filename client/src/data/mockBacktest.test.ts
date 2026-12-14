import { expect, test } from "bun:test";
import type { BacktestEvent, RunSpec, RunSummary } from "@/gen";
import { mockBacktests as bt } from "./mockBacktest";

const spec = (strategy: string): RunSpec => ({
  strategy,
  markets: ["pacifica:BTC", "phoenix:ETH"],
  interval: "1h",
  from: 1_700_000_000,
  to: 1_700_000_000 + 30 * 86_400,
  capital: 1000,
  slippageBps: 2,
});

/** Runs to the end; returns every event. */
function run(s: RunSpec): Promise<BacktestEvent[]> {
  return new Promise((resolve, reject) => {
    const events: BacktestEvent[] = [];
    bt.backtestRun(s, (e) => {
      events.push(e);
      if (e.type === "done") resolve(events);
    }).catch(reject);
  });
}

const doneOf = (events: BacktestEvent[]) => (events.at(-1) as { summary: RunSummary }).summary;

test("a run streams fetching → running → done and keeps its result", async () => {
  const events = await run(spec("sma_cross"));
  expect(events.filter((e) => e.type === "fetching").length).toBe(2);
  expect(events.some((e) => e.type === "running")).toBe(true);
  const summary = doneOf(events);
  expect(summary.status).toBe("done");
  const result = await bt.backtestResult(summary.id);
  expect(result.stats.trades).toBe(result.trades.length);
  expect(result.equity[0].equity).toBeCloseTo(1000, -1);
  expect((await bt.backtestRuns())[0].id).toBe(summary.id);
});

test("raise in the strategy fails at that line; cancel stops a run", async () => {
  await bt.strategyWrite("boom", "x = 1\nraise ValueError()\n");
  const failed = doneOf(await run(spec("boom")));
  expect(failed.status).toBe("failed");
  expect(failed.error?.line).toBe(2);

  const done = new Promise<RunSummary>((resolve) => {
    void bt
      .backtestRun(spec("sma_cross"), (e) => e.type === "done" && resolve(e.summary))
      .then((id) => bt.backtestCancel(id));
  });
  expect((await done).status).toBe("cancelled");
});

test("strategy names are checked", async () => {
  await expect(bt.strategyWrite("../x", "")).rejects.toMatchObject({ kind: "rejected" });
  await expect(bt.backtestRun(spec("missing"), () => {})).rejects.toMatchObject({ kind: "rejected" });
  await bt.strategyDelete("boom");
  expect(await bt.strategies()).toEqual(["sma_cross"]);
});

test("a cohort streams progress then one summary", async () => {
  const events: BacktestEvent[] = [];
  const spec = { strategy: "sma_cross", dexes: [], createdFrom: 0, createdTo: 86_400, horizonSecs: 86_400, interval: "1h", capital: 100, slippageBps: 2, maxPools: 5 };
  await new Promise<void>((resolve) => void bt.backtestCohort(spec, (e) => (events.push(e), e.type === "cohortDone" && resolve())));
  expect(events.map((e) => e.type)).toEqual(["cohort", "cohort", "cohort", "cohortDone"]);
  const last = events.at(-1);
  expect(last?.type === "cohortDone" && last.summary.done).toBe(3);
});
