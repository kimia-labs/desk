import { useEffect } from "react";
import type { Market, MarketRef } from "@/model";
import { loadSpot } from "@/data/connect";
import { findMarket, useMarket } from "@/store/market";

/** The ref's market; a saved spot token is listed again on first use (spot markets aren't preloaded). */
export function useResolvedMarket(ref: MarketRef | undefined): Market | undefined {
  const market = useMarket(() => ref && findMarket(ref));
  // before that there is no data source to ask
  const ready = useMarket((s) => s.ready);
  useEffect(() => {
    if (ready && !market && ref?.venue === "solana") loadSpot(ref.symbol).catch(() => {});
  }, [ready, market, ref?.venue, ref?.symbol]);
  return market;
}
