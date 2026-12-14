import { create } from "zustand";
import { persist } from "zustand/middleware";
import { toast } from "sonner";
import type { BacktestEvent, BacktestResult, CohortSummary, RunSummary } from "@/gen";
import { source, toErrorDto } from "@/data/source";
import { persistStorage } from "@/lib/persist";
import { cohortSpecOf, specOf, type CohortForm, type RunForm } from "./math";

// Backtest window state: the open strategy, the run form, the live run and the runs shown.

export type LiveRun = {
  id?: string;
  stage: "starting" | "fetching" | "waiting" | "running" | "cohort";
  market?: string;
  done?: number;
  total?: number;
  /** wait ends at (ms) */
  waitUntil?: number;
  progress: number;
};

/** A run on screen: its summary, then its result once loaded. */
export type Shown = { summary: RunSummary; result?: BacktestResult; error?: string };

export type Tab = "overview" | "trades" | "data";

type State = {
  strategies: string[] | null;
  listError?: string;
  name: string | null;
  code: string;
  /** what's on disk */
  saved: string;
  form: RunForm;
  /** run the form's markets, or the strategy over recorded launches */
  mode: "markets" | "cohort";
  cohort: CohortForm;
  cohortResult: CohortSummary | null;
  runOnSave: boolean;
  live: LiveRun | null;
  /** strategy `print` lines of the latest run */
  logs: string[];
  runs: RunSummary[] | null;
  shown: Shown | null;
  compare: Shown | null;
  tab: Tab;
  /** editor jump request (n bumps so the same line can be asked twice) */
  jump: { line: number; n: number } | null;
};

const MAX_LOGS = 1_000;
const NAME_RE = /^[A-Za-z0-9_-]{1,64}$/;
export const isStrategyName = (s: string) => NAME_RE.test(s);

const NEW_STRATEGY = `"""@pyne"""
from pynecore.lib import close, script, strategy, ta

@script.strategy("New strategy")
def main():
    if ta.crossover(close, ta.sma(close, 20)):
        strategy.entry("long", strategy.long)
    if ta.crossunder(close, ta.sma(close, 20)):
        strategy.close("long")
`;

const DEFAULT_FORM: RunForm = { markets: [], interval: "1h", range: "90d", from: "", to: "", capital: "10000", slippageBps: "2" };
const DEFAULT_COHORT: CohortForm = { from: "", to: "", horizon: "3d", maxPools: "20" };

export const useBacktest = create<State>()(
  persist(
    (): State => ({
      strategies: null,
      name: null,
      code: "",
      saved: "",
      form: DEFAULT_FORM,
      mode: "markets",
      cohort: DEFAULT_COHORT,
      cohortResult: null,
      runOnSave: false,
      live: null,
      logs: [],
      runs: null,
      shown: null,
      compare: null,
      tab: "overview",
      jump: null,
    }),
    {
      name: "backtest",
      storage: persistStorage,
      version: 1,
      partialize: (s) => ({ form: s.form, mode: s.mode, cohort: s.cohort, runOnSave: s.runOnSave, name: s.name }),
    },
  ),
);

const set = useBacktest.setState;
const get = useBacktest.getState;
const fail = (what: string, e: unknown) => toast.error(`${what}: ${toErrorDto(e).message}`);
export const isDirty = (s: Pick<State, "code" | "saved">) => s.code !== s.saved;

/** Strategy list + past runs; opens the last strategy and shows the newest run. */
export async function loadAll() {
  await refreshStrategies();
  const names = get().strategies ?? [];
  const last = get().name;
  if (names.length) await openStrategy(last && names.includes(last) ? last : names[0], { skipSave: true });
  else set({ name: null, code: "", saved: "" });
  const runs = await source.backtestRuns().catch((e) => (fail("Past runs", e), []));
  set({ runs });
  if (runs[0] && !get().shown) await showRun(runs[0].id);
}

async function refreshStrategies() {
  try {
    set({ strategies: await source.strategies(), listError: undefined });
  } catch (e) {
    set({ strategies: [], listError: toErrorDto(e).message });
  }
}

/** Unsaved edits are saved before switching (no prompt, nothing lost). */
export async function openStrategy(name: string, opts: { skipSave?: boolean } = {}) {
  if (!opts.skipSave && isDirty(get()) && !(await save())) return;
  try {
    const code = await source.strategyRead(name);
    set({ name, code, saved: code, jump: null });
  } catch (e) {
    fail(`Open ${name}`, e);
  }
}

export const setCode = (code: string) => set({ code });

/** Writes the editor to disk. Returns false (and toasts) on failure. */
export async function save(opts: { andRun?: boolean } = {}): Promise<boolean> {
  const { name, code } = get();
  if (!name) return false;
  try {
    await source.strategyWrite(name, code);
    set({ saved: code });
  } catch (e) {
    fail("Save", e);
    return false;
  }
  if (opts.andRun ?? get().runOnSave) void autoRun();
  return true;
}

/** File changed on disk (external editor). Reload unless the editor has unsaved edits. */
export async function onExternalChange(modifiedMs: number) {
  const { name } = get();
  if (!name) return;
  if (modifiedMs === 0) {
    toast.warning(`${name}.py was deleted on disk`);
    return refreshStrategies();
  }
  const disk = await source.strategyRead(name).catch(() => null);
  if (disk === null || disk === get().saved) return; // our own save
  if (isDirty(get())) {
    toast.warning(`${name}.py changed on disk`, {
      action: { label: "Reload", onClick: () => set({ code: disk, saved: disk }) },
    });
    return;
  }
  set({ code: disk, saved: disk });
  if (get().runOnSave) void autoRun();
}

/** New strategy: a copy of `from` (a starter or any strategy), else a blank template. */
export async function createStrategy(name: string, from?: string) {
  if (!(await saveIfDirty())) return;
  try {
    const code = from ? await source.strategyRead(from) : NEW_STRATEGY;
    await source.strategyWrite(name, code);
    await refreshStrategies();
    set({ name, code, saved: code, jump: null });
  } catch (e) {
    fail("New strategy", e);
  }
}

export async function renameStrategy(to: string) {
  const { name, code } = get();
  if (!name || to === name) return;
  try {
    await source.strategyWrite(to, code);
    await source.strategyDelete(name);
    await refreshStrategies();
    set({ name: to, saved: code });
  } catch (e) {
    fail("Rename", e);
  }
}

export async function deleteStrategy() {
  const { name } = get();
  if (!name) return;
  try {
    await source.strategyDelete(name);
  } catch (e) {
    return fail("Delete", e);
  }
  await refreshStrategies();
  const next = get().strategies?.[0];
  if (next) await openStrategy(next, { skipSave: true });
  else set({ name: null, code: "", saved: "" });
}

const saveIfDirty = async () => !isDirty(get()) || (await save({ andRun: false }));

// ---------- runs ----------

export const setForm = (patch: Partial<RunForm>) => set((s) => ({ form: { ...s.form, ...patch } }));

// cohorts spend CoinGecko credits: only an explicit Run starts one
const autoRun = () => get().mode === "markets" && run();

export const setCohort = (patch: Partial<CohortForm>) => set((s) => ({ cohort: { ...s.cohort, ...patch } }));

export async function run() {
  if (get().mode === "cohort") return runCohort();
  if (get().live) return;
  if (!(await saveIfDirty())) return;
  const spec = specOf(get().form, get().name, Date.now());
  if (typeof spec === "string") return void toast.error(spec);
  set({ live: { stage: "starting", progress: 0 }, logs: [], jump: null });
  try {
    const id = await source.backtestRun(spec, onEvent);
    set((s) => (s.live ? { live: { ...s.live, id } } : {}));
  } catch (e) {
    set({ live: null });
    fail("Run", e);
  }
}

async function runCohort() {
  if (get().live) return;
  if (!(await saveIfDirty())) return;
  const spec = cohortSpecOf(get().form, get().cohort, get().name);
  if (typeof spec === "string") return void toast.error(spec);
  set({ live: { stage: "starting", progress: 0 }, logs: [], cohortResult: null });
  try {
    const id = await source.backtestCohort(spec, onEvent);
    set((s) => (s.live ? { live: { ...s.live, id } } : {}));
  } catch (e) {
    set({ live: null });
    fail("Cohort", e);
  }
}

function onEvent(e: BacktestEvent) {
  switch (e.type) {
    case "fetching":
      return set((s) => ({ live: s.live && { ...s.live, stage: "fetching", market: e.market, done: e.done, total: e.total } }));
    case "waiting":
      return set((s) => ({ live: s.live && { ...s.live, stage: "waiting", waitUntil: Date.now() + e.retryMs } }));
    case "running":
      return set((s) => ({ live: s.live && { ...s.live, stage: "running", progress: e.progress } }));
    case "log":
      return set((s) => ({ logs: s.logs.length < MAX_LOGS ? [...s.logs, e.line] : s.logs }));
    case "done":
      set((s) => ({ live: null, runs: [e.summary, ...(s.runs ?? []).filter((r) => r.id !== e.summary.id)], compare: null }));
      return void showRun(e.summary.id, e.summary);
    case "cohort":
      return set((s) => ({ live: s.live && { ...s.live, stage: "cohort", done: e.done, total: e.total, progress: e.done / (e.total || 1) } }));
    case "cohortDone":
      set({ live: null, cohortResult: e.summary });
      return void source.backtestRuns().then((runs) => set({ runs }), (err) => fail("Past runs", err));
  }
}

export async function cancel() {
  const id = get().live?.id;
  if (id) await source.backtestCancel(id).catch((e) => fail("Cancel", e));
}

async function load(summary: RunSummary): Promise<Shown> {
  if (summary.status !== "done") return { summary };
  try {
    return { summary, result: await source.backtestResult(summary.id) };
  } catch (e) {
    return { summary, error: toErrorDto(e).message };
  }
}

const summaryOf = (id: string) => get().runs?.find((r) => r.id === id);

/** Shows a run (newest first in `runs`); a failed run jumps the editor to its line. */
export async function showRun(id: string, known?: RunSummary) {
  const summary = known ?? summaryOf(id);
  if (!summary) return;
  set({ shown: { summary }, compare: null });
  const shown = await load(summary);
  if (get().shown?.summary.id === id) set({ shown });
}

/** Second run drawn as a dashed line; same id again clears it. */
export async function compareWith(id: string | null) {
  const summary = id ? summaryOf(id) : undefined;
  if (!summary || get().compare?.summary.id === id) return set({ compare: null });
  set({ compare: { summary } });
  const shown = await load(summary);
  if (get().compare?.summary.id === id) set({ compare: shown });
}

export const jumpTo = (line: number) => set((s) => ({ jump: { line, n: (s.jump?.n ?? 0) + 1 } }));
export const setTab = (tab: Tab) => set({ tab });
