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

/** What each withdrawal costs at the venue, taken out of the amount that arrives. */
const WITHDRAW_FEE_USD: Record<FundsVenue, number> = { phoenix: 0.5, pacifica: 1 };

/**
 * A move with no proof on Solana that it arrived: Pacifica credits deposits and pays out
 * withdrawals by itself, so the balance on the other side is all there is to watch.
 */
export type Watched = { direction: FundsDirection; expected: number; before: number; prev: number };

export const watched = (venue: FundsVenue, direction: FundsDirection, amount: number, before: number): Watched => ({
  direction,
  expected: direction === "withdraw" ? amount - WITHDRAW_FEE_USD[venue] : amount,
  before,
  prev: before,
});

/** Room for funding, fees or a small fill that lands in the same balance. */
const isNear = (rise: number, expected: number) => Math.abs(rise - expected) <= Math.max(0.02, expected * 0.01);

/**
 * Has `move` arrived, now that its balance reads `now`? Only a rise of about the expected size
 * counts, since the start or since the last read: other money coming in is not it. One arrival
 * settles one move, so the rest of `open` start from after it.
 */
export function isCredited(move: Watched, now: number, open: Iterable<Watched> = []): boolean {
  const hit = isNear(now - move.before, move.expected) || isNear(now - move.prev, move.expected);
  move.prev = now;
  if (!hit) return false;
  for (const other of open) {
    if (other === move || other.direction !== move.direction) continue;
    other.before += move.expected;
    other.prev = now;
  }
  return true;
}
