import { useEffect } from "react";
import { create } from "zustand";
import type { PairState } from "@/gen";
import { source } from "@/data/source";
import { notifyUser } from "@/lib/notify";
import { ALERT_TEXT, pairAlerts, pairCoin, pairMetrics, type PairAlert } from "@/lib/pairs";
import { hasWallet, useAccount } from "@/store/account";
import { useMarket } from "@/store/market";

// Funding-arb pairs, newest first (null = not loaded yet).
// `pair` stream events land at once (data/connect.ts → putPair); the poll re-syncs the list and
// re-checks alerts against moving marks and positions.

const POLL_MS = 2_000;

export const usePairs = create<{ pairs: PairState[] | null }>()(() => ({ pairs: null }));

/** Applies a pair returned by pairOpen / pairClose before the next poll. */
export function putPair(pair: PairState) {
  const rest = (usePairs.getState().pairs ?? []).filter((p) => p.id !== pair.id);
  usePairs.setState({ pairs: [pair, ...rest].sort((a, b) => b.openedAt - a.openedAt) });
}

/** Conditions already told, per pair: an alert fires only on the transition into one. */
const raised = new Map<string, Set<PairAlert>>();

export function checkAlerts(pairs: PairState[]) {
  const positions = useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [];
  const { tickers } = useMarket.getState();
  const held = pairs.filter((p) => p.status === "open" || p.status === "unhedged");
  for (const id of raised.keys()) if (!held.some((p) => p.id === id)) raised.delete(id);
  for (const pair of held) {
    const now = new Set(pairAlerts(pairMetrics(pair, positions, tickers)));
    const before = raised.get(pair.id) ?? new Set();
    for (const alert of now) if (!before.has(alert)) notifyUser(`${pairCoin(pair)} pair: ${ALERT_TEXT[alert]}`, { id: `pair-${pair.id}-${alert}`, duration: Infinity });
    raised.set(pair.id, now);
  }
}

async function poll(alerts: boolean) {
  const { wallet } = useAccount.getState();
  if (!source || !hasWallet(wallet)) return;
  try {
    const pairs = await source.pairs();
    if (useAccount.getState().wallet.pubkey !== wallet.pubkey) return;
    usePairs.setState({ pairs });
    if (alerts) checkAlerts(pairs);
  } catch {
    // next poll retries; Positions keeps the last list
  }
}

/** Mounted once per window: keeps the pair list fresh. Only the main window raises the alerts, or each would come twice. */
export function usePairWatch(alerts = true) {
  useEffect(() => {
    void poll(alerts);
    const timer = setInterval(() => void poll(alerts), POLL_MS);
    return () => clearInterval(timer);
  }, [alerts]);
}
