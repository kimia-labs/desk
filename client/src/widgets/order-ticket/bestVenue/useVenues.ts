import { useShallow } from "zustand/react/shallow";
import { tickerSub, useSubs } from "@/data/connect";
import { compareVenues, peersOf, type Comparison, type RouteInput, type VenueState } from "@/lib/bestVenue";
import type { Market } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { useMarginMode } from "@/store/marginMode";
import { useMarket } from "@/store/market";
import { useUi } from "@/store/ui";

/** Every venue's state right now, straight from the stores: also the last look before an order leaves. */
export function readVenues(peers: Market[]): VenueState[] {
  const { books, tickers, feeds } = useMarket.getState();
  const { desk, wallet } = useAccount.getState();
  const { venueGates } = useUi.getState();
  return peers.map((market) => {
    const isUnlinked = market.venue === "hyperliquid" && !wallet.hyperliquid;
    return {
      market,
      book: books[market.id],
      ticker: tickers[market.id],
      feed: feeds[market.venue],
      account: desk?.venues.find((v) => v.venue === market.venue),
      gate: isUnlinked ? "not_onboarded" : venueGates[market.venue],
    };
  });
}

/** Live comparison of `input` across the coin's venues; null when off or the coin trades on one venue only. */
export function useVenues(market: Market, input: RouteInput, isOn: boolean): Comparison | null {
  const markets = useMarket((s) => s.markets);
  const listed = isOn ? peersOf(market, markets) : [];
  const peers = listed.length > 1 ? listed : [];
  useSubs(peers.flatMap((m) => [tickerSub(m), { type: "book" as const, venue: m.venue, symbol: m.symbol }]));
  useMarginMode(peers, useAccount((s) => canTrade(s.wallet)));
  // re-render on the peers' data only; the values are read together below
  useMarket(useShallow((s) => peers.flatMap((m) => [s.books[m.id], s.tickers[m.id], s.feeds[m.venue]])));
  useAccount((s) => peers.length > 0 && s.desk);
  useUi((s) => peers.length > 0 && s.venueGates);
  // age counts too: the ticket re-renders every second (useNow), so a silent venue drops out
  return peers.length > 0 ? compareVenues(readVenues(peers), market, input, Date.now()) : null;
}
