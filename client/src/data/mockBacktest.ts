import type { BacktestEvent, BacktestResult, BtPoint, BtTrade, CohortSummary, RunSpec, RunSummary } from "@/gen";
import type { DataSource } from "./source";

// Mock backtests: in-memory strategies and runs, a fake run that streams the same events as Rust
// (fetching → running → done). A strategy containing `raise` fails at that line, so the UI's
// error state can be exercised.

type BacktestApi = Pick<
  DataSource,
  | "backtestRun"
  | "backtestCohort"
  | "backtestCancel"
  | "backtestRuns"
  | "backtestResult"
  | "backtestTables"
  | "backtestTable"
  | "backtestTableOpen"
  | "backtestReveal"
  | "strategies"
  | "strategyRead"
  | "strategyWrite"
  | "strategyDelete"
  | "strategyOpenExternal"
  | "strategyWatch"
  | "backtestWindowOpen"
  | "lspStart"
  | "lspSend"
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

const MOCK_TRADES = 53;

/** Deterministic: a drawdown around 40–55% of the range, 53 trades (one liquidated, the last still open). */
function fakeResult(spec: RunSpec): BacktestResult {
  const n = Math.min(MAX_POINTS, Math.max(2, Math.floor((spec.to - spec.from) / 3600)));
  const step = (spec.to - spec.from) / (n - 1);
  let equity = spec.capital;
  let peak = equity;
  let maxDrawdown = 0;
  const curve: BtPoint[] = Array.from({ length: n }, (_, i) => {
    const dip = i > n * 0.4 && i < n * 0.55 ? -0.004 : 0;
    if (i > 0) equity *= 1 + Math.sin(i / 7) * 0.004 + 0.0012 + dip; // starts at capital
    peak = Math.max(peak, equity);
    maxDrawdown = Math.max(maxDrawdown, 1 - equity / peak);
    return { time: Math.round(spec.from + i * step), equity };
  });
  const span = spec.to - spec.from;
  const trades: BtTrade[] = Array.from({ length: MOCK_TRADES }, (_, i) => {
    const entryTime = Math.round(spec.from + ((i + 0.5) / MOCK_TRADES) * span);
    const liquidated = i === 21;
    const pnl = liquidated ? -spec.capital * 0.04 : spec.capital * 0.006 * (Math.sin(i * 1.7) + 0.25);
    const entryPrice = 100 + Math.sin(i / 5) * 8;
    return {
      market: spec.markets[0],
      side: i % 3 === 0 ? "short" : "long",
      size: 0.1,
      entryTime,
      entryPrice,
      ...(i === MOCK_TRADES - 1 ? {} : { exitTime: entryTime + Math.round(span / MOCK_TRADES / 2), exitPrice: entryPrice + pnl / 0.1 }),
      pnl,
      fees: 0.08,
      funding: -0.02,
      liquidated,
    };
  });
  const netPnl = equity - spec.capital;
  const closed = trades.filter((t) => t.exitTime !== undefined);
  return {
    stats: {
      netPnl,
      returnPct: netPnl / spec.capital,
      maxDrawdown,
      sharpe: 1.4,
      winRate: closed.filter((t) => t.pnl > 0).length / closed.length,
      profitFactor: 2,
      trades: trades.length,
      fees: 0.08 * trades.length,
      funding: -0.02 * trades.length,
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

const TABLE_NAMES: Record<string, string> = {
  "output/trades.csv": "Trades",
  "output/equity.csv": "Equity",
  "tables/signals.csv": "signals",
  "data/pacifica-BTC.csv": "pacifica:BTC candles",
};

/** The CSVs a real run folder would hold, built from the mock result. */
function mockTables(id: string): Map<string, string> {
  const r = results.get(id) ?? reject("no result for this run");
  const utc = (s?: number) => (s === undefined ? "" : new Date(s * 1000).toISOString().slice(0, 16).replace("T", " "));
  const csv = (rows: (string | number | boolean)[][]) => rows.map((row) => row.join(",")).join("\n") + "\n";
  const trades = r.trades.map((t) => [t.market, t.side, t.size, utc(t.entryTime), t.entryPrice, utc(t.exitTime), t.exitPrice ?? "", t.pnl, t.fees, t.funding, t.liquidated]);
  return new Map([
    ["output/trades.csv", csv([["market", "side", "size", "entry_time", "entry_price", "exit_time", "exit_price", "pnl", "fees", "funding", "liquidated"], ...trades])],
    ["output/equity.csv", csv([["time", "equity"], ...r.equity.map((p) => [utc(p.time), p.equity])])],
    ["tables/signals.csv", csv([["time", "fast", "slow", "note"], ...r.equity.slice(0, 50).map((p, i) => [utc(p.time), 100 + i, 99 + i, i % 7 ? "" : '"cross, up"'])])],
    ["data/pacifica-BTC.csv", csv([["time", "open", "high", "low", "close", "volume"], ...r.equity.map((p) => [p.time, 100, 101, 99, 100.5, 12])])],
  ]);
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
        // a venue rate limit between markets, so the UI's wait state shows
        if (step === 1 && spec.markets.length > 1) onEvent({ type: "waiting", retryMs: STEP_MS });
        return;
      }
      const progress = (step - spec.markets.length) / RUN_STEPS;
      if (progress < 1) {
        onEvent({ type: "log", line: `bar ${Math.round(progress * 100)}%: close ${(100 + progress * 3).toFixed(2)}` });
        return onEvent({ type: "running", progress });
      }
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
  /** Fake cohort of up to 3 tokens; one died. No child runs are kept. */
  async backtestCohort(spec, onEvent) {
    if (!strategies.has(spec.strategy)) reject(`strategy ${spec.strategy}: not found`);
    const id = `${String(Date.now()).padStart(13, "0")}-${String(nextId++).padStart(4, "0")}`;
    const total = Math.min(spec.maxPools, 3);
    let done = 0;
    const end = () => {
      clearInterval(timer);
      cancels.delete(id);
      const returns = [0.42, -0.31, 0.08].slice(0, done);
      const summary: CohortSummary = { id, done, total, estCredits: total, childRunIds: [] };
      if (done) {
        summary.hitRate = returns.filter((r) => r > 0).length / done;
        summary.meanReturn = returns.reduce((a, b) => a + b, 0) / done;
        summary.medianReturn = [...returns].sort((a, b) => a - b)[Math.floor(done / 2)];
        summary.diedPct = done > 1 ? 1 / done : 0;
      }
      onEvent({ type: "cohortDone", summary });
    };
    const timer = setInterval(() => {
      onEvent({ type: "cohort", done: ++done, total });
      if (done === total) end();
    }, STEP_MS);
    cancels.set(id, end);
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
  async backtestTables(id) {
    return [...mockTables(id)].map(([file, csv]) => ({
      file,
      name: TABLE_NAMES[file] ?? file,
      group: file.startsWith("output/") ? "run" : file.startsWith("tables/") ? "strategy" : "input",
      rows: csv.split("\n").length - 2,
      bytes: csv.length,
    }));
  },
  async backtestTable(id, file) {
    return { csv: mockTables(id).get(file) ?? reject(`not a table of this run: ${file}`), truncated: false };
  },
  async backtestTableOpen() {
    reject("Opening a spreadsheet needs the desktop app");
  },
  async backtestReveal() {
    reject("Showing the run folder needs the desktop app");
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
  async lspStart() {
    return reject("The language server needs the desktop app");
  },
  async lspSend() {
    reject("The language server needs the desktop app");
  },
};
