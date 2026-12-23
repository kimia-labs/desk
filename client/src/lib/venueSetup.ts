import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { shortKey } from "@/lib/format";
import { openExternal } from "@/lib/persist";
import { authorize } from "@/lib/touchId";
import type { WalletStatus } from "@/model";
import { setWallet } from "@/store/account";
import { useUi } from "@/store/ui";

// One-time venue setup, shared by the order ticket's CTA and Settings → Venues.
// Approvals always ask for Touch ID or the password, whatever the unlock window.

// measured live 2026-12-08: 0.0279 SOL incl. fees
export const PHOENIX_RENT_NOTE = "One-time setup. Needs about 0.03 SOL in the wallet for account rent.";

/** Rust `tx::INSUFFICIENT_SOL`: simulation showed the wallet can't cover rent/fees. */
export const INSUFFICIENT_SOL = "insufficient_sol";

async function run(what: string, command: () => Promise<void>): Promise<boolean> {
  if (!(await authorize(what, { always: true }))) {
    toast.info(`${what}: cancelled`);
    return false;
  }
  try {
    await command();
    return true;
  } catch (e) {
    const err = toErrorDto(e);
    // sent but unconfirmed: a blind retry can do it twice
    if (err.kind === "unknown") {
      toast.warning(`${what}: no confirmation. It may have gone through; check before trying again.`, { duration: Infinity });
      return false;
    }
    if (err.code === BETA_CODE) useUi.getState().setVenueGate("pacifica", "beta_required");
    // checked before signing: nothing was sent, the fix is topping up SOL
    if (err.code === INSUFFICIENT_SOL) {
      toast.warning(`${what}: not enough SOL`, { description: `${err.message} Nothing was sent.`, duration: 15_000 });
      return false;
    }
    toast.error(`${what} failed`, { description: err.message });
    return false;
  }
}

/** Pacifica's 403 for wallets without beta access (Rust `Error::Rejected` code). */
export const BETA_CODE = "beta_access_required";

export async function claimPacificaBeta(code: string): Promise<boolean> {
  if (!(await run("Redeem Pacifica beta code", () => source.pacificaClaimAccess(code)))) return false;
  useUi.getState().setVenueGate("pacifica", null);
  toast.success("Pacifica beta access unlocked");
  return true;
}

export async function activatePhoenix() {
  if (!(await run("Activate Phoenix", () => source.phoenixRegister()))) return;
  useUi.getState().setVenueGate("phoenix", null);
  toast.success("Phoenix activated");
}

export async function approvePacificaKey() {
  if (!(await run("Approve Pacifica trading key", () => source.pacificaBindAgent()))) return;
  useUi.getState().setVenueGate("pacifica", null);
  // key is bound either way; a failed refresh just leaves the old status
  await source.walletStatus().then(setWallet, () => {});
  toast.success("Pacifica trading key approved");
}

export const HYPERLIQUID_API_URL = "https://app.hyperliquid.xyz/API";
export const HYPERLIQUID_FUNDS_URL = "https://app.hyperliquid.xyz/portfolio";

export function linkedHyperliquid(wallet: WalletStatus) {
  setWallet(wallet);
  useUi.getState().setVenueGate("hyperliquid", null);
  toast.success("Hyperliquid linked", { description: wallet.hyperliquid && `Trades go to ${shortKey(wallet.hyperliquid)}` });
}

/** Reads the account now; the answer also reaches the desk. */
export async function refreshHyperliquid() {
  try {
    await source.account("hyperliquid");
    toast.success("Hyperliquid balances updated");
  } catch (e) {
    toast.error("Hyperliquid balances not updated", { description: toErrorDto(e).message });
  }
}

/** Deposits and withdrawals need the main EVM wallet, which Desk never holds: they happen on
 *  Hyperliquid, and the balances are read again when the user is back. */
export function openHyperliquidFunds() {
  void openExternal(HYPERLIQUID_FUNDS_URL);
  window.addEventListener("focus", () => void refreshHyperliquid(), { once: true });
}

export async function unlinkHyperliquid() {
  try {
    setWallet(await source.hyperliquidUnlink());
    toast.success("Hyperliquid unlinked. Open orders and positions stay on Hyperliquid.");
  } catch (e) {
    toast.error("Hyperliquid not unlinked", { description: toErrorDto(e).message });
  }
}
