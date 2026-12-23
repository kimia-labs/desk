import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { CREDIT_WAIT_MS, isCredited, watched, type FundsStep, type Watched } from "@/lib/funds";
import { VENUE_LABEL } from "@/model";
import { refreshWalletBalances, useAccount } from "@/store/account";
import { useUi, type FundsDirection, type FundsVenue } from "@/store/ui";

// Follows deposits and withdrawals until they arrive, whether or not the dialog is still open.

const POLL_MS = 5_000;
/** Once a move is slow. */
const SLOW_POLL_MS = 30_000;
const GIVE_UP_MS = 3_600_000;

/** The balance a move ends up in, read now. A venue without an account yet holds 0. */
export async function readBalance(venue: FundsVenue, direction: FundsDirection): Promise<number> {
  if (direction === "withdraw") return (await source.walletBalances()).usdc;
  try {
    const { collateralUsd } = await source.account(venue);
    if (collateralUsd === undefined) throw new Error(`${VENUE_LABEL[venue]} balance not loaded`);
    return collateralUsd;
  } catch (e) {
    if (toErrorDto(e).kind === "not_onboarded") return 0;
    throw e;
  }
}

/** The money is there: tell the user and refresh what shows it. */
export function arrived(venue: FundsVenue, direction: FundsDirection) {
  void refreshWalletBalances();
  // funded now: the ticket's "not activated / deposit" gate no longer applies
  if (direction === "deposit") useUi.getState().setVenueGate(venue, null);
  toast.success(direction === "deposit" ? `${VENUE_LABEL[venue]}: deposit credited` : `${VENUE_LABEL[venue]}: withdrawal received in your wallet`);
}

/** Moves of the wallet on screen that have not arrived. */
const open = new Set<Watched>();

/** Watches a sent move for an hour. `onStep`: "done" once it is there, "slow" after a while without it. */
export async function watchCredit(venue: FundsVenue, direction: FundsDirection, amount: number, before: number, onStep: (step: FundsStep) => void) {
  const move = watched(venue, direction, amount, before);
  const owner = useAccount.getState().wallet.pubkey;
  const startedAt = Date.now();
  let isSlow = false;
  open.add(move);
  try {
    while (Date.now() - startedAt < GIVE_UP_MS) {
      await new Promise((r) => setTimeout(r, isSlow ? SLOW_POLL_MS : POLL_MS));
      if (useAccount.getState().wallet.pubkey !== owner) return;
      const now = await readBalance(venue, direction).catch(() => null);
      if (useAccount.getState().wallet.pubkey !== owner) return;
      if (now !== null && isCredited(move, now, open)) {
        onStep("done");
        return arrived(venue, direction);
      }
      if (!isSlow && Date.now() - startedAt >= CREDIT_WAIT_MS) {
        isSlow = true;
        onStep("slow");
      }
    }
  } finally {
    open.delete(move);
  }
}
