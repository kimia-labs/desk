import { useMemo } from "react";
import { create } from "zustand";
import { source } from "@/data/source";
import type { WalletToken } from "@/gen";
import { formatUsd } from "@/lib/format";
import type { Desk, Position, Sub, VenueAccount, WalletBalances, WalletStatus } from "@/model";
import { useSensitive } from "@/lib/sensitive";
import { refreshLossLimit } from "@/store/lossLimit";
import { STALE_AFTER_MS, VENUES, useMarket, type Feed } from "@/store/market";
import { usePairs } from "@/store/pairs";
import { useSession } from "@/store/session";
import { useUi } from "@/store/ui";

// Cache of wallet status + the desk snapshot, filled only by data/connect.ts.

type AccountStore = {
  wallet: WalletStatus;
  /** false until the source has answered once: "none" before that means unknown, not absent */
  walletLoaded: boolean;
  /** null until the first desk event (or with no wallet) */
  desk: Desk | null;
  /** The wallet's own SOL/USDC (outside every venue); null = not loaded / no wallet. */
  walletBalances: WalletBalances | null;
  /** Its other tokens; null = not loaded. */
  walletTokens: WalletToken[] | null;
  /** +1 each time a wallet is left: a React key that drops what its screens held. */
  walletEpoch: number;
};

export const useAccount = create<AccountStore>()(() => ({
  wallet: { kind: "none", wallets: [], storage: "file", passwordSet: false, touchId: false },
  walletLoaded: false,
  desk: null,
  walletBalances: null,
  walletTokens: null,
  walletEpoch: 0,
}));

/** Wallet changes drop the old desk and balances; the stream / next poll send the new ones. */
export function setWallet(wallet: WalletStatus) {
  const { pubkey: left } = useAccount.getState().wallet;
  const changed = left !== wallet.pubkey;
  useAccount.setState({
    wallet,
    walletLoaded: true,
    ...(wallet.kind === "none" || (left && changed) ? { desk: null } : {}),
    ...(wallet.kind === "none" || changed ? { walletBalances: null, walletTokens: null } : {}),
  });
  if (left && changed) leaveWallet();
  if (changed && hasWallet(wallet)) {
    void refreshWalletBalances();
    void refreshWalletTokens();
  }
}

/** Nothing loaded, opened or half-approved for the last wallet may carry over to the next. */
function leaveWallet() {
  useSensitive.getState().request?.finish(false);
  if (useSession.getState().isUnlocking) void useSession.getState().finishUnlock(false);
  useSession.setState({ isUnlocked: false, lockAt: undefined });
  usePairs.setState({ pairs: null });
  useUi.setState({ venueGates: {}, funds: null, sendOpen: false, ticketIntent: null, designerDraft: null, designerCommand: null });
  useAccount.setState((s) => ({ walletEpoch: s.walletEpoch + 1 }));
  const { wallet } = useAccount.getState();
  refreshLossLimit().catch(() => {});
  if (!hasWallet(wallet)) return;
  // the stream's first desk of the new wallet may have come before this
  source.desk().then(
    (desk) => useAccount.getState().wallet.pubkey === wallet.pubkey && useAccount.setState({ desk }),
    () => {},
  );
}

/** One RPC call; data/connect.ts polls it, deposit/withdraw flows call it right after a move. */
export async function refreshWalletBalances() {
  const { wallet } = useAccount.getState();
  if (!hasWallet(wallet)) return;
  const balances = await source.walletBalances().catch(() => null);
  if (balances && useAccount.getState().wallet.pubkey === wallet.pubkey) useAccount.setState({ walletBalances: balances });
}

/** Token accounts and their prices; data/connect.ts polls it, swaps call it right after. A failed read keeps the last one. */
export async function refreshWalletTokens() {
  const { wallet } = useAccount.getState();
  if (!hasWallet(wallet)) return;
  const tokens = await source.walletTokens().catch(() => null);
  if (tokens && useAccount.getState().wallet.pubkey === wallet.pubkey) useAccount.setState({ walletTokens: tokens });
}

const SOL_VENUES = ["pacifica", "phoenix"] as const;
/** Kept on while a wallet is open: its SOL needs a price on every board (shell/Watchdogs). */
export const SOL_PRICE_SUBS: Sub[] = SOL_VENUES.map((venue) => ({ type: "ticker", venue, symbol: "SOL" }));

/** SOL price from a perp venue; undefined until one has streamed. */
export const useSolUsd = () => useMarket((s) => SOL_VENUES.map((v) => s.tickers[`${v}:SOL`]?.mark ?? s.tickers[`${v}:SOL`]?.last).find((p) => p && p > 0));

/** A USD sum. `isPartial`: something that belongs in it isn't loaded or has no price yet. */
export type Total = { usd: number | null; isPartial: boolean };

export type WalletUsd = Total & {
  sol?: number;
  usdc?: number;
  tokensUsd: number;
  /** Tokens nobody has a trustworthy price for: named, not counted, and no reason to call the total partial. */
  unpriced: number;
};

export function walletUsd(balances: WalletBalances | null, tokens: WalletToken[] | null, solUsd: number | undefined): WalletUsd {
  const tokensUsd = tokens?.reduce((s, t) => s + (t.usd ?? 0), 0) ?? 0;
  const unpriced = tokens?.filter((t) => t.usd === null).length ?? 0;
  if (!balances) return { usd: null, isPartial: true, tokensUsd, unpriced };
  const noSolPrice = balances.sol > 0 && !solUsd;
  return { ...balances, usd: balances.usdc + balances.sol * (solUsd ?? 0) + tokensUsd, isPartial: noSolPrice || tokens === null, tokensUsd, unpriced };
}

/** Everything the wallet itself holds, in USD. */
export function useWalletUsd(): WalletUsd {
  return walletUsd(
    useAccount((s) => s.walletBalances),
    useAccount((s) => s.walletTokens),
    useSolUsd(),
  );
}

export function totalUsd(desk: Desk | null, wallet: Total): Total {
  if (!desk && wallet.usd === null) return { usd: null, isPartial: true };
  // cut off before its account was read once: its equity shows as 0
  const missing = desk?.venues.some((v) => v.status === "disconnected" && v.collateralUsd == null && v.venue !== "jupiter_predict");
  return { usd: (desk?.totalEquityUsd ?? 0) + (wallet.usd ?? 0), isPartial: !desk || missing === true || wallet.isPartial };
}

/** Everything the wallet owns: venue equity + what it holds itself. */
export function useTotalUsd(): Total {
  return totalUsd(
    useAccount((s) => s.desk),
    useWalletUsd(),
  );
}

export const TOTAL_PARTIAL = "Some balances or prices are not loaded yet";

/** "—" until something is known; says so when it isn't all of it. */
export const totalText = ({ usd, isPartial }: Total) => (usd === null ? "—" : `${formatUsd(usd)}${isPartial ? " partial" : ""}`);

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
