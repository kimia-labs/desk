import type { ErrorDto } from "@/model";
import type { FundsDirection, FundsVenue } from "@/store/ui";

// Deposit/withdraw rules and the dialog's step logic, kept pure for tests.

export type FundsAsset = "USDC" | "SOL";

export const ASSET_DECIMALS: Record<FundsAsset, number> = { USDC: 6, SOL: 9 };

/** Assets each venue moves, and per-direction minimums (venue rules). */
export const FUNDS_RULES: Record<FundsVenue, { assets: FundsAsset[]; min: Record<FundsDirection, number>; note: Record<FundsDirection, string> }> = {
  phoenix: {
    assets: ["USDC", "SOL"],
    min: { deposit: 0, withdraw: 0 },
    note: {
      deposit: "Network fee under 0.001 SOL. Credited as soon as the transaction confirms.",
      withdraw: "USDC withdrawals pay a 0.50 USDC venue fee. Network fee under 0.001 SOL.",
    },
  },
  pacifica: {
    assets: ["USDC"],
    min: { deposit: 10, withdraw: 1 },
    note: {
      deposit: "Minimum 10 USDC. Pacifica credits it shortly after the transaction confirms.",
      withdraw: "1 USDC fee. Pacifica sends it to your wallet, usually within a few minutes.",
    },
  },
};

/**
 * - form: entering an amount
 * - sending: Touch ID / password, then signed, sent and confirmed on Solana (one call)
 * - crediting: confirmed; waiting for the funds to show up on the other side
 * - done / slow: credited, or not yet after the wait (it still lands on its own)
 * - failed: rejected, nothing moved
 * - unknown: sent but unconfirmed; it may have gone through: never offer a blind retry
 */
export type FundsStep = "form" | "sending" | "crediting" | "done" | "slow" | "failed" | "unknown";

/** How long to watch for the credit before saying it's slow. */
export const CREDIT_WAIT_MS = 120_000;

/** Failure → next step. Cancelled approval goes back to the form. */
export function stepAfterError(e: ErrorDto): { step: FundsStep; message: string } {
  if (e.kind === "unknown") return { step: "unknown", message: "No confirmation from Solana. It may have gone through: check your balance or the explorer before trying again." };
  if (e.kind === "signer" && /cancel/i.test(e.message)) return { step: "form", message: "Approval cancelled. Nothing was sent." };
  if (e.kind === "not_onboarded")
    return { step: "failed", message: "This wallet isn't activated on this venue yet. Nothing was sent. Activate it (one-time), then deposit." };
  return { step: "failed", message: e.message };
}

/**
 * Has the move landed? Deposits: venue collateral rose by most of the amount (fees, SOL price
 * moves). Withdrawals: the wallet balance of that asset rose at all (venue fees come off).
 */
export function isCredited(direction: FundsDirection, amount: number, before: number, now: number | undefined, solUsd?: number): boolean {
  if (now === undefined) return false;
  const rise = now - before;
  if (direction === "withdraw") return rise > 0;
  const expected = solUsd === undefined ? amount : amount * solUsd;
  return rise >= expected * 0.9;
}
