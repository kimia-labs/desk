import type { RunSpec, StrategyFill, StrategyLimits, StrategyRun } from "@/gen";
import { mockBacktests } from "./mockBacktest";
import type { DataSource } from "./source";

// Mock paper and live strategies. A bar "closes" every second: the fake strategy holds a position
// for 4 bars, then is flat for 4. Everything shown follows from the start time, so the main and
// the Backtest window (two pages) agree through localStorage. Same gate and limits text as Rust.

type StrategyApi = Pick<DataSource, "strategyRuns" | "strategyPaper" | "strategyGoLive" | "strategyResume" | "strategyStop">;

type Saved = Pick<StrategyRun, "id" | "mode" | "status" | "message" | "backtestId" | "limits" | "startedAt"> & {
  spec: RunSpec;
  /** ms it ran before the last pause or stop */
  ranMs: number;
  /** running since (ms) */
  since: number;
};

const KEY = "mock:strategy-runs";
const BAR_MS = 1_000;
const HOLD_BARS = 4;
const MIN_PAPER_BARS = 20;
const PRICE = 100;
const TAKER_FEE = 0.0004;
/** share of the capital each trade uses */
const SIZE = 0.5;
const KEEP_FILLS = 50;

let memory: Saved[] = [];
const hasStorage = typeof localStorage !== "undefined";
const read = (): Saved[] => (hasStorage ? JSON.parse(localStorage.getItem(KEY) ?? "[]") : memory);
const write = (runs: Saved[]) => {
  memory = runs;
  if (hasStorage) localStorage.setItem(KEY, JSON.stringify(runs));
};

const refuse = (message: string): never => {
  throw { kind: "rejected", code: "strategy", message };
};

const priceAt = (bar: number) => PRICE * (1 + 0.01 * Math.sin(bar / 3) + bar * 0.0002);
const ranFor = (r: Saved, now: number) => r.ranMs + (r.status === "running" ? now - r.since : 0);

export function viewOf(r: Saved, now: number): StrategyRun {
  const bars = Math.floor(ranFor(r, now) / BAR_MS);
  const size = Number(((r.spec.capital * SIZE) / PRICE).toFixed(2));
  const fills: StrategyFill[] = [];
  let [position, avgPrice, realized, fees, closedTrades] = [0, 0, 0, 0, 0];
  for (let bar = HOLD_BARS; bar <= bars; bar += HOLD_BARS) {
    const price = priceAt(bar);
    const isEntry = position === 0;
    const pnl = isEntry ? 0 : position * (price - avgPrice);
    const fee = size * price * TAKER_FEE;
    realized += pnl - fee;
    fees += fee;
    if (!isEntry) closedTrades++;
    [position, avgPrice] = isEntry ? [size, price] : [0, 0];
    fills.unshift({ at: r.startedAt + bar * BAR_MS, side: isEntry ? "buy" : "sell", size, price, fee, pnl });
  }
  const price = priceAt(bars);
  const pnl = realized + position * (price - avgPrice);
  const run: StrategyRun = {
    id: r.id,
    mode: r.mode,
    status: r.status,
    backtestId: r.backtestId,
    spec: r.spec,
    startedAt: r.startedAt,
    bars,
    lastBar: Math.floor((r.startedAt + bars * BAR_MS) / 1000),
    target: position,
    position,
    avgPrice,
    price,
    equity: r.spec.capital + pnl,
    pnl,
    dayPnl: pnl,
    fees,
    funding: 0,
    closedTrades,
    fills: fills.slice(0, KEEP_FILLS),
  };
  if (r.message) run.message = r.message;
  if (r.limits) run.limits = r.limits;
  if (r.mode === "paper" && bars < MIN_PAPER_BARS) run.liveNeeds = `needs ${MIN_PAPER_BARS - bars} more paper bars`;
  return run;
}

let nextId = 0;
function start(from: Pick<Saved, "backtestId" | "spec">, limits?: StrategyLimits): StrategyRun {
  const now = Date.now();
  const id = `${String(now).padStart(13, "0")}-${String(nextId++).padStart(4, "0")}`;
  const run: Saved = { id, mode: limits ? "live" : "paper", status: "running", ...from, limits, startedAt: now, since: now, ranMs: 0 };
  write([run, ...read()]);
  return viewOf(run, now);
}

function end(id: string, status: "paused" | "stopped", message: string): StrategyRun {
  const now = Date.now();
  const runs = read();
  const run = runs.find((r) => r.id === id) ?? refuse("no such strategy run");
  if (run.status !== "stopped") Object.assign(run, { ranMs: ranFor(run, now), status, message });
  write(runs);
  return viewOf(run, now);
}

/** Like Rust: live strategies pause when Desk locks. */
export function pauseMockLive() {
  for (const r of read()) if (r.mode === "live" && r.status === "running") end(r.id, "paused", "Desk locked");
}

export const mockStrategies: StrategyApi = {
  async strategyRuns() {
    return read().map((r) => viewOf(r, Date.now()));
  },
  async strategyPaper(backtestId) {
    const run = (await mockBacktests.backtestRuns()).find((r) => r.id === backtestId && r.status === "done") ?? refuse("only a finished backtest can be paper traded");
    if (run.spec.markets.some((m) => !/^(pacifica|phoenix):/.test(m))) refuse("paper and live run on Pacifica and Phoenix perps only");
    return start({ backtestId, spec: run.spec });
  },
  async strategyGoLive(paperId, limits) {
    const paper = (await mockStrategies.strategyRuns()).find((r) => r.id === paperId && r.mode === "paper") ?? refuse("start from a paper run");
    if (paper.liveNeeds) refuse(`not ready for live: ${paper.liveNeeds}`);
    if (!(limits.maxPositionUsd > 0 && limits.maxDailyLossUsd > 0)) refuse("max position and max daily loss must be above 0");
    if (read().some((r) => r.mode === "live" && r.status !== "stopped" && r.spec.markets[0] === paper.spec.markets[0])) refuse("another live strategy already trades this market");
    return start({ backtestId: paper.backtestId, spec: paper.spec }, limits);
  },
  async strategyResume(id) {
    const runs = read();
    const run = runs.find((r) => r.id === id && r.status === "paused") ?? refuse("only a paused strategy can resume");
    Object.assign(run, { status: "running", message: undefined, since: Date.now() });
    write(runs);
    return viewOf(run, Date.now());
  },
  async strategyStop(id) {
    const run = read().find((r) => r.id === id) ?? refuse("no such strategy run");
    const isOpen = run.mode === "live" && viewOf(run, Date.now()).position !== 0;
    return end(id, "stopped", isOpen ? "Stopped. Its position is still open." : "Stopped.");
  },
};

/** Panic: ends every live run, paused ones too. */
export async function stopMockLive() {
  const live = read().filter((r) => r.mode === "live" && r.status !== "stopped");
  for (const r of live) await mockStrategies.strategyStop(r.id);
  return live.length;
}
