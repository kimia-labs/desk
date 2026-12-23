import { useEffect } from "react";
import { create } from "zustand";
import { source } from "@/data/source";
import type { MarginMode } from "@/gen";
import { startPoll } from "@/lib/usePoll";
import type { Market } from "@/model";
import { useAccount } from "@/store/account";

// The account's cross / isolated choice per market, as last read from the venue.

const REREAD_MS = 30_000;
const useModes = create<{ modes: Record<string, MarginMode> }>()(() => ({ modes: {} }));
// each wallet has its own choices
const keyOf = (market: Market) => `${useAccount.getState().wallet.pubkey ?? ""} ${market.id}`;

const heldMode = (market: Market) =>
  useAccount.getState().desk?.venues.find((v) => v.venue === market.venue)?.positions.find((p) => p.kind === "perp" && p.symbol === market.symbol)?.marginMode;

/** How a new order's margin is held here; undefined = not read yet, or the venue doesn't say. */
export function marginModeOf(market: Market): MarginMode | undefined {
  if (market.kind !== "perp") return undefined;
  return market.isolatedOnly ? "isolated" : (heldMode(market) ?? useModes.getState().modes[keyOf(market)]);
}

export async function readMarginMode(market: Market): Promise<void> {
  const key = keyOf(market);
  const mode = await source.marginMode(market.venue, market.symbol).catch(() => null);
  if (mode && useModes.getState().modes[key] !== mode) useModes.setState((s) => ({ modes: { ...s.modes, [key]: mode } }));
}

/** Reads the markets' modes now and every 30 s. Returns the first one's. */
export function useMarginMode(markets: Market[], isOn: boolean): MarginMode | undefined {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const ids = markets.map((m) => m.id).join(" ");
  useEffect(() => {
    const asked = markets.filter((m) => m.kind === "perp" && !m.isolatedOnly);
    if (!isOn || asked.length === 0) return;
    return startPoll(() => Promise.all(asked.map(readMarginMode)), REREAD_MS);
    // the ids stand for the markets
  }, [ids, isOn, pubkey]);
  useModes((s) => s.modes);
  useAccount(() => markets[0] && heldMode(markets[0]));
  return markets[0] && marginModeOf(markets[0]);
}
