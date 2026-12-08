import type { BacktestEvent, BacktestResult, BtPoint, BtTrade, RunSpec, RunSummary } from "@/gen";
import type { DataSource } from "./source";

// Mock backtests: in-memory strategies and runs, a fake run that streams the same events as Rust
// (fetching → running → done). A strategy containing `raise` fails at that line, so the UI's
// error state can be exercised.

type BacktestApi = Pick<
  DataSource,
  | "backtestRun"
  | "backtestCancel"
  | "backtestRuns"
  | "backtestResult"
  | "strategies"
  | "strategyRead"
  | "strategyWrite"
  | "strategyDelete"
  | "strategyOpenExternal"
  | "strategyWatch"
  | "backtestWindowOpen"
>;

const STEP_MS = 150;
const RUN_STEPS = 5;
const MAX_POINTS = 500;
const NAME_RE = /^[A-Za-z0-9_-]{1,64}$/;

const SMA_TEMPLATE = `"""@pyne"""
from pynecore.lib import close, script, strategy, ta

@script.strategy("SMA cross")
def main():
    fast, slow = ta.sma(close, 10), ta.sma(close, 30)
    if ta.crossover(fast, slow):
        strategy.entry("long", strategy.long)
    if ta.crossunder(fast, slow):
        strategy.close("long")
`;

const strategies = new Map<string, string>([["sma_cross", SMA_TEMPLATE]]);
const summaries: RunSummary[] = [];
const results = new Map<string, BacktestResult>();
const cancels = new Map<string, () => void>();
let nextId = 0;

const reject = (message: string): never => {
  throw { kind: "rejected", message };
};

function checkName(name: string) {
  if (!NAME_RE.test(name)) reject("strategy names use letters, digits, - and _ (max 64)");
}

function fakeResult(spec: RunSpec): BacktestResult {
  const n = Math.min(MAX_POINTS, Math.max(2, Math.floor((spec.to - spec.from) / 3600)));
  const step = (spec.to - spec.from) / (n - 1);
  let equity = spec.capital;
  const curve: BtPoint[] = Array.from({ length: n }, (_, i) => {
    equity *= 1 + Math.sin(i / 7) * 0.004 + 0.0005;
    return { time: Math.round(spec.from + i * step), equity };
  });
  const trades: BtTrade[] = [0.2, 0.5, 0.8].map((at, i) => {
    const entryTime = Math.round(spec.from + at * (spec.to - spec.from));
    const pnl = (i === 1 ? -1 : 1) * spec.capital * 0.01;
    return {
      market: spec.markets[0],
      side: i === 1 ? "short" : "long",
      size: 0.1,
      entryTime,
      entryPrice: 100,
      exitTime: entryTime + 3600 * 12,
      exitPrice: 100 + pnl / 0.1,
      pnl,
      fees: 0.08,
      funding: -0.02,
      liquidated: false,
    };
  });
  const netPnl = equity - spec.capital;
  return {
    stats: {
      netPnl,
      returnPct: netPnl / spec.capital,
      maxDrawdown: 0.031,
      sharpe: 1.4,
      winRate: 2 / 3,
      profitFactor: 2,
      trades: trades.length,
      fees: 0.24,
      funding: -0.06,
      exposure: 0.4,
    },
    trades,
    equity: curve,
  };
}

/** `raise` in the strategy → a failed run pointing at that line. */
function failure(code: string) {
  const line = code.split("\n").findIndex((l) => l.includes("raise"));
  if (line < 0) return undefined;
  return { message: "ValueError: raised by the strategy", line: line + 1, trace: "Traceback (most recent call last): …" };
}

function finish(summary: RunSummary, onEvent: (e: BacktestEvent) => void) {
  cancels.delete(summary.id);
  summaries.unshift(summary);
  onEvent({ type: "done", summary });
}

export const mockBacktests: BacktestApi = {
  async backtestRun(spec, onEvent) {
    const code = strategies.get(spec.strategy) ?? reject(`strategy ${spec.strategy}: not found`);
    if (!spec.markets.length) reject("pick 1 to 8 markets");
    const id = `${String(Date.now()).padStart(13, "0")}-${String(nextId++).padStart(4, "0")}`;
    const base = { id, spec, createdAt: Date.now() };
    let step = 0;
    const timer = setInterval(() => {
      step += 1;
      if (step <= spec.markets.length) {
        onEvent({ type: "fetching", market: spec.markets[step - 1], done: step, total: spec.markets.length });
        return;
      }
      const progress = (step - spec.markets.length) / RUN_STEPS;
      if (progress < 1) return onEvent({ type: "running", progress });
      clearInterval(timer);
      const error = failure(code);
      if (error) return finish({ ...base, status: "failed", error }, onEvent);
      const result = fakeResult(spec);
      results.set(id, result);
      finish({ ...base, status: "done", stats: result.stats }, onEvent);
    }, STEP_MS);
    cancels.set(id, () => {
      clearInterval(timer);
      finish({ ...base, status: "cancelled" }, onEvent);
    });
    return id;
  },
  async backtestCancel(id) {
    (cancels.get(id) ?? reject("run is not running"))();
  },
  async backtestRuns() {
    return [...summaries];
  },
  async backtestResult(id) {
    return results.get(id) ?? reject("no result for this run");
  },
  async strategies() {
    return [...strategies.keys()].sort();
  },
  async strategyRead(name) {
    checkName(name);
    return strategies.get(name) ?? reject(`strategy ${name}: not found`);
  },
  async strategyWrite(name, code) {
    checkName(name);
    strategies.set(name, code);
  },
  async strategyDelete(name) {
    checkName(name);
    if (!strategies.delete(name)) reject(`strategy ${name}: not found`);
  },
  async strategyOpenExternal() {
    reject("External editors need the desktop app");
  },
  // the browser mock has no files to watch
  async strategyWatch(name) {
    checkName(name);
    return () => {};
  },
  async backtestWindowOpen() {
    window.open(`${location.pathname}?window=backtest`, "backtest");
  },
};
