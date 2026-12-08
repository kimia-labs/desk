import { useMemo } from "react";
import { create } from "zustand";
import { source } from "@/data/source";
import type { Desk, Position, VenueAccount, WalletBalances, WalletStatus } from "@/model";
import { STALE_AFTER_MS, VENUES, useMarket, type Feed } from "@/store/market";

// Cache of wallet status + the desk snapshot, filled only by data/connect.ts.

type AccountStore = {
  wallet: WalletStatus;
  /** false until the source has answered once: "none" before that means unknown, not absent */
  walletLoaded: boolean;
  /** null until the first desk event (or with no wallet) */
  desk: Desk | null;
  /** The wallet's own SOL/USDC (outside every venue); null = not loaded / no wallet. */
  walletBalances: WalletBalances | null;
};

export const useAccount = create<AccountStore>()(() => ({
  wallet: { kind: "none", storage: "file", passwordSet: false, touchId: false },
  walletLoaded: false,
  desk: null,
  walletBalances: null,
}));

/** Wallet changes drop the old desk and balances; the stream / next poll send the new ones. */
export function setWallet(wallet: WalletStatus) {
  const changed = useAccount.getState().wallet.pubkey !== wallet.pubkey;
  useAccount.setState({
    wallet,
    walletLoaded: true,
    ...(wallet.kind === "none" ? { desk: null } : {}),
    ...(wallet.kind === "none" || changed ? { walletBalances: null } : {}),
  });
  if (changed && hasWallet(wallet)) void refreshWalletBalances();
}

/** One RPC call; data/connect.ts polls it, deposit/withdraw flows call it right after a move. */
export async function refreshWalletBalances() {
  if (!hasWallet(useAccount.getState().wallet)) return;
  const balances = await source.walletBalances().catch(() => null);
  if (balances) useAccount.setState({ walletBalances: balances });
}

const SOL_MARKETS = ["pacifica:SOL", "phoenix:SOL"];

/** Wallet SOL + USDC in USD (SOL at the venue price). null until both are known. */
export function useWalletUsd(): { sol: number; usdc: number; totalUsd: number } | null {
  const balances = useAccount((s) => s.walletBalances);
  const solUsd = useMarket((s) => SOL_MARKETS.map((id) => s.tickers[id]?.mark ?? s.tickers[id]?.last).find((p) => p && p > 0));
  if (!balances) return null;
  return { ...balances, totalUsd: balances.usdc + balances.sol * (solUsd ?? 0) };
}

/** Everything the wallet owns: venue equity + wallet SOL/USDC. */
export function useTotalUsd(): number {
  const venuesUsd = useAccount((s) => s.desk?.totalEquityUsd ?? 0);
  return venuesUsd + (useWalletUsd()?.totalUsd ?? 0);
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
