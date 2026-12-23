import type { OrderLogEntry } from "@/gen";
import type { VenueAccount, WalletBalances, WalletStatus } from "@/model";

export type StepId = "wallet" | "backup" | "fund" | "deposit" | "order" | "stop";
export type GuideStep = { id: StepId; title: string; detail: string; isDone: boolean };

export type GuideFacts = {
  wallet: WalletStatus;
  balances: WalletBalances | null;
  venues: VenueAccount[];
  fills: number;
  log: OrderLogEntry[];
};

/** Enough to say the wallet was funded: fees, and something to trade with. */
const MIN_SOL = 0.01;
const MIN_USDC = 1;

/** The way to a first protected trade, each step read from what the wallet and the venues say now. */
export function guideSteps({ wallet, balances, venues, fills, log }: GuideFacts): GuideStep[] {
  const canSign = wallet.kind === "key";
  const active = wallet.wallets.find((w) => w.active);
  const perps = venues.filter((v) => v.venue !== "jupiter_predict");
  const isDeposited = perps.some((v) => (v.collateralUsd ?? v.equityUsd) > 0);
  const isFunded = isDeposited || (balances !== null && balances.sol >= MIN_SOL && balances.usdc >= MIN_USDC);
  const accepted = log.filter((e) => e.wallet === wallet.pubkey && e.outcome === "accepted");
  const hasOrder = fills > 0 || venues.some((v) => v.positions.length > 0 || v.openOrders.length > 0) || accepted.some((e) => e.action === "place" || e.action === "swap");
  const hasStop = perps.some((v) => v.positions.some((p) => p.stopLoss !== undefined)) || accepted.some((e) => (e.action === "set_stops" || e.action === "place") && e.what.includes("stop-loss"));
  return [
    { id: "wallet", title: "Make or import a wallet", detail: wallet.kind === "watch_only" ? "This one is watch-only: it can't trade." : "Your key stays on this Mac.", isDone: canSign },
    { id: "backup", title: "Back up the wallet", detail: "Write the key down off this Mac. Without it, a lost Mac means lost funds.", isDone: canSign && active?.needsBackup === false },
    { id: "fund", title: "Put funds in the wallet", detail: "Send it USDC to trade with and about 0.05 SOL for fees, from an exchange or another wallet.", isDone: canSign && isFunded },
    { id: "deposit", title: "Deposit to a venue", detail: "Perps trade from a venue account. Buying tokens needs no deposit.", isDone: canSign && isDeposited },
    { id: "order", title: "Send a first order", detail: "Start small: the smallest size a market takes is enough to see how it works.", isDone: canSign && hasOrder },
    { id: "stop", title: "Set a stop-loss", detail: "In Positions, or with TP/SL in the ticket. The venue keeps it, so it works with Desk closed.", isDone: canSign && hasStop },
  ];
}
