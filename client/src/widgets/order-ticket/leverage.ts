import { useEffect, useState } from "react";
import { source } from "@/data/source";
import { startPoll } from "@/lib/usePoll";
import { leverageOn, type RouteInput } from "@/lib/bestVenue";
import { VENUE_LABEL, type Market, type Position } from "@/model";
import { marginModeOf } from "@/store/marginMode";

/** Basis for estimates while the venue's own setting isn't known. */
const ASSUMED = 5;
const REREAD_MS = 30_000;

/** What the ticket knows about leverage on its market. */
export type TicketLeverage = {
  /** Used for sizing and estimates. */
  value: number;
  /** Set on the venue with the order; undefined leaves the account as it is. */
  toSend: number | undefined;
  /** False: the venue hasn't said and the trader hasn't picked, so `value` is a guess. */
  isKnown: boolean;
};

/**
 * Phoenix has no leverage setting. An isolated order there still needs a number: how much margin goes with it, the whole
 * value when none is sent.
 */
export const phoenixHasNone = (market: Market) => market.venue === "phoenix" && marginModeOf(market) !== "isolated";

/** What a routed order carries; undefined leaves the venue's own setting. */
export const sentLeverage = (market: Market, input: RouteInput) => (phoenixHasNone(market) ? undefined : market.venue === "phoenix" ? leverageOn(market, input) : input.setLeverage);

/** What the trader chose, for one market only. */
export type LeveragePick = { marketId: string; value: number };

/** `current`: what the venue has (undefined: not read). `picked`: what the trader chose in this ticket. */
export function ticketLeverage(market: Market, current: number | undefined, picked: number | undefined, reduceOnly: boolean): TicketLeverage {
  const value = picked ?? current ?? Math.min(ASSUMED, market.maxLeverage ?? ASSUMED);
  const isPhoenix = market.venue === "phoenix" && !phoenixHasNone(market);
  // closing must never touch the account's setting
  const toSend = reduceOnly || phoenixHasNone(market) ? undefined : isPhoenix ? value : picked;
  return { value, toSend, isKnown: isPhoenix || (picked ?? current) !== undefined };
}

/** Warnings for every open position whose leverage this order changes. `current` belongs to `market`. */
export function leverageChanges(targets: Market[], market: Market, positions: Position[], current: number | undefined, toSend: number | undefined): string[] {
  if (toSend === undefined) return [];
  return targets.flatMap((m) => {
    const known = m.id === market.id ? current : undefined;
    const isOpen = positions.some((p) => p.kind === "perp" && p.venue === m.venue && p.symbol === m.symbol);
    if (m.venue === "phoenix" || !isOpen || known === toSend) return [];
    return `Changes leverage on your open ${m.symbol} position on ${VENUE_LABEL[m.venue]} ${known === undefined ? "" : `from ${known}x `}to ${toSend}x`;
  });
}

/** Leverage row of the review for an order going to `targets`. */
export function leverageText(targets: Market[], market: Market, lev: TicketLeverage): string {
  if (targets.every(phoenixHasNone)) return "Set by Phoenix";
  if (lev.toSend !== undefined) return targets.some(phoenixHasNone) ? `${lev.toSend}x, except Phoenix` : `${lev.toSend}x`;
  return lev.isKnown && targets.every((m) => m.id === market.id) ? `${lev.value}x` : "Venue setting";
}

/** The account's leverage on this market; undefined until read, or when the venue has none. Read again when `isIdle` turns true. */
export function useVenueLeverage(market: Market, isOn: boolean, isIdle: boolean): number | undefined {
  const [read, setRead] = useState<{ marketId: string; value: number | null }>();
  const { id, venue, symbol } = market;
  useEffect(() => {
    if (!isOn || !isIdle || venue === "phoenix") return;
    let alive = true;
    const stop = startPoll(async () => {
      const value = await source.leverage(venue, symbol).catch(() => null);
      if (alive) setRead({ marketId: id, value });
    }, REREAD_MS);
    return () => {
      alive = false;
      stop();
    };
  }, [id, venue, symbol, isOn, isIdle]);
  return read?.marketId === id ? (read.value ?? undefined) : undefined;
}
