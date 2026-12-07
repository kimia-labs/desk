import { useMemo } from "react";
import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { Desk, Position, Ticker, Venue, VenueAccount } from "@/model";
import { COLLATERAL, POSITION_SEEDS } from "@/mock/catalog";
import { STALE_AFTER_MS, useMarket, type Feed } from "@/store/market";
import { persistStorage } from "@/lib/persist";

export type Wallet = { pubkey: string; mode: "keypair" | "watch" };
export type OpenPosition = Omit<Position, "mark" | "uPnl" | "equityUsd">;

type AccountStore = {
  wallet: Wallet | null;
  positions: OpenPosition[];
  collateral: Record<Venue, number>;
  setWallet: (wallet: Wallet | null) => void;
  closePosition: (index: number, realizedUsd: number) => void;
  addFill: (fill: OpenPosition, costUsd: number) => void;
};

export const useAccount = create<AccountStore>()(
  persist(
    (set) => ({
      wallet: null,
      positions: POSITION_SEEDS,
      collateral: COLLATERAL,
      setWallet: (wallet) => set({ wallet }),
      closePosition: (index, realizedUsd) =>
        set((s) => {
          const closed = s.positions[index];
          if (!closed) return s;
          const credit = closed.kind === "prediction" ? realizedUsd : closed.margin + realizedUsd;
          return {
            positions: s.positions.filter((_, i) => i !== index),
            collateral: { ...s.collateral, [closed.venue]: s.collateral[closed.venue] + credit },
          };
        }),
      addFill: (fill, costUsd) =>
        set((s) => ({
          positions: [...s.positions, fill],
          collateral: { ...s.collateral, [fill.venue]: s.collateral[fill.venue] - costUsd },
        })),
    }),
    { name: "account", storage: persistStorage, partialize: (s) => ({ wallet: s.wallet }) },
  ),
);

/** Mark for a position: perps = last price, predictions = price of the held outcome. */
export function markOf(p: OpenPosition, tickers: Record<string, Ticker>): number | undefined {
  const last = tickers[`${p.venue}:${p.symbol}`]?.last;
  if (last === undefined) return undefined;
  return p.side === "no" ? 1 - last : last;
}

export function valuePosition(p: OpenPosition, tickers: Record<string, Ticker>): Position {
  const mark = markOf(p, tickers) ?? p.entry;
  const direction = p.side === "short" ? -1 : 1;
  const uPnl = (mark - p.entry) * p.size * direction;
  const equityUsd = p.kind === "prediction" ? mark * p.size : p.margin + uPnl;
  return { ...p, mark, uPnl, equityUsd };
}

function venueStatus(feed: Feed, now: number): VenueAccount["status"] {
  if (feed.status === "error") return "disconnected";
  if (feed.status === "live" && now - feed.updatedAt > STALE_AFTER_MS) return "stale";
  return "ok";
}

/** Live desk for the sidebar, Balances and Positions. Shared read; neither renders the other. */
export function useDesk(): Desk {
  const tickers = useMarket((s) => s.tickers);
  const feeds = useMarket((s) => s.feeds);
  const positions = useAccount((s) => s.positions);
  const collateral = useAccount((s) => s.collateral);
  return useMemo(() => buildDesk(positions, collateral, tickers, feeds), [positions, collateral, tickers, feeds]);
}

/** Unified desk balance. Rust (account.rs) owns this later; same math. */
export function buildDesk(
  positions: OpenPosition[],
  collateral: Record<Venue, number>,
  tickers: Record<string, Ticker>,
  feeds: Record<Venue, Feed>,
  now = Date.now(),
): Desk {
  const venues = (Object.keys(collateral) as Venue[]).map((venue): VenueAccount => {
    const valued = positions.filter((p) => p.venue === venue).map((p) => valuePosition(p, tickers));
    const uPnl = valued.reduce((sum, p) => sum + p.uPnl, 0);
    const marginUsedUsd = valued.reduce((sum, p) => sum + p.margin, 0);
    const predictionValue = valued.filter((p) => p.kind === "prediction").reduce((sum, p) => sum + p.equityUsd, 0);
    const collateralUsd = collateral[venue];
    const equityUsd = venue === "jupiter_predict" ? collateralUsd + predictionValue : collateralUsd + marginUsedUsd + uPnl;
    return {
      venue,
      status: venueStatus(feeds[venue], now),
      equityUsd,
      uPnl,
      positions: valued,
      // ponytail: mock limit orders aren't stored yet; real ones come from the venue feeds
      openOrders: [],
      collateralUsd,
      availableUsd: collateralUsd,
      marginUsedUsd,
    };
  });
  return {
    totalEquityUsd: venues.reduce((sum, v) => sum + v.equityUsd, 0),
    uPnl: venues.reduce((sum, v) => sum + v.uPnl, 0),
    venues,
  };
}
