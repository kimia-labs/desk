import { useMemo } from "react";
import { create } from "zustand";
import type { Desk, Position, VenueAccount, WalletStatus } from "@/model";
import { STALE_AFTER_MS, VENUES, useMarket, type Feed } from "@/store/market";

// Cache of wallet status + the desk snapshot, filled only by data/connect.ts.

type AccountStore = {
  wallet: WalletStatus;
  /** false until the source has answered once: "none" before that means unknown, not absent */
  walletLoaded: boolean;
  /** null until the first desk event (or with no wallet) */
  desk: Desk | null;
};

export const useAccount = create<AccountStore>()(() => ({ wallet: { kind: "none", storage: "file", passwordSet: false, touchId: false }, walletLoaded: false, desk: null }));

/** Wallet changes drop the old desk; the stream sends the new one. */
export function setWallet(wallet: WalletStatus) {
  useAccount.setState({ wallet, walletLoaded: true, ...(wallet.kind === "none" ? { desk: null } : {}) });
}

export const hasWallet = (w: WalletStatus) => w.kind !== "none";
export const canTrade = (w: WalletStatus) => w.kind !== "none" && w.kind !== "watch_only";

function feedStatus(feed: Feed, now: number): VenueAccount["status"] {
  if (feed.status === "error") return "disconnected";
  if (feed.status === "live" && now - feed.updatedAt > STALE_AFTER_MS) return "stale";
  return "ok";
}

/** Desk for the sidebar, Balances, Positions; zeroed per venue until one arrives. */
export function useDesk(): Desk {
  const desk = useAccount((s) => s.desk);
  const feeds = useMarket((s) => s.feeds);
  return useMemo(() => {
    if (desk) return desk;
    const now = Date.now();
    const venues = VENUES.map(
      (venue): VenueAccount => ({ venue, status: feedStatus(feeds[venue], now), equityUsd: 0, uPnl: 0, positions: [], openOrders: [] }),
    );
    return { totalEquityUsd: 0, uPnl: 0, venues };
  }, [desk, feeds]);
}

export function usePositions(): Position[] {
  const desk = useAccount((s) => s.desk);
  return useMemo(() => desk?.venues.flatMap((v) => v.positions) ?? [], [desk]);
}
