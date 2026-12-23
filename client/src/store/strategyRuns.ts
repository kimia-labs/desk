import { useEffect } from "react";
import { create } from "zustand";
import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import type { StrategyLimits, StrategyRun } from "@/gen";
import { startPoll } from "@/lib/usePoll";
import { canTrade, useAccount } from "@/store/account";
import { useSession } from "@/store/session";

// Paper and live strategies. Rust runs them and tells the user when one ends by itself; this is
// the last list read, polled by whichever window is open.

const POLL_MS = 2_000;

export const useStrategyRuns = create<{ runs: StrategyRun[] }>(() => ({ runs: [] }));

export const isActive = (r: StrategyRun) => r.status !== "stopped";
/** Live runs that could still trade: paused ones too, they can be resumed. */
export const activeLive = (runs: StrategyRun[]) => runs.filter((r) => r.mode === "live" && isActive(r));

const refresh = async () => useStrategyRuns.setState({ runs: await source.strategyRuns() });

export function useStrategyPolling() {
  useEffect(() => startPoll(refresh, POLL_MS), []);
}

/** Runs the call, reports a failure, re-reads the list. True when it worked. */
async function act(what: string, call: () => Promise<unknown>): Promise<boolean> {
  try {
    await call();
    return true;
  } catch (e) {
    toast.error(`${what}: ${toErrorDto(e).message}`, { duration: Infinity });
    return false;
  } finally {
    await refresh().catch(() => {});
  }
}

export const startPaper = (backtestId: string) => act("Paper trade", () => source.strategyPaper(backtestId));

/** Re-reads wallet, security mode and lock state: the other window may have changed them. */
export async function syncAuth() {
  const [wallet, mode] = await Promise.all([source.walletStatus(), source.securityGet(), useSession.getState().refresh()]);
  useAccount.setState({ wallet, walletLoaded: true });
  useSession.setState({ mode });
}

/** Touch ID or password, like a trade. Without a trading key, or in every-trade mode, Rust says why it refuses. */
const unlocked = async () => {
  const { wallet: shown, walletLoaded } = useAccount.getState();
  await syncAuth().catch(() => {});
  if (walletLoaded && shown.pubkey !== useAccount.getState().wallet.pubkey) {
    toast.error("The wallet changed. Check which one is shown and try again");
    return false;
  }
  const { mode, ensureUnlocked } = useSession.getState();
  return mode.mode !== "session" || !canTrade(useAccount.getState().wallet) || ensureUnlocked();
};

/** False when the unlock was cancelled or Rust refused. */
export async function goLive(paperId: string, limits: StrategyLimits): Promise<boolean> {
  if (!(await unlocked())) return false;
  return act("Go live", () => source.strategyGoLive(paperId, limits));
}

export async function resumeStrategy(run: StrategyRun): Promise<boolean> {
  if (run.mode === "live" && !(await unlocked())) return false;
  return act("Resume", () => source.strategyResume(run.id));
}

export const stopStrategy = (id: string) => act("Stop", () => source.strategyStop(id));
export const stopLiveStrategies = () => act("Stop strategies", () => source.strategyStopLive());
