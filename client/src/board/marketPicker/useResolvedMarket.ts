import { useEffect } from "react";
import type { Market, MarketRef } from "@/model";
import { loadSpot } from "@/data/connect";
import { findMarket, useMarket } from "@/store/market";

/** The ref's market; a saved spot token is listed again on first use (spot markets aren't preloaded). */
export function useResolvedMarket(ref: MarketRef): Market | undefined {
  const market = useMarket(() => findMarket(ref));
  useEffect(() => {
    if (!market && ref.venue === "solana") loadSpot(ref.symbol).catch(() => {});
  }, [market, ref.venue, ref.symbol]);
  return market;
}
