import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { openExternal } from "@/lib/persist";
import { authorize } from "@/lib/touchId";
import { setWallet } from "@/store/account";
import { useUi } from "@/store/ui";

// One-time venue setup, shared by the order ticket's CTA and Settings → Venues.
// Approvals always ask for Touch ID or the password, whatever the unlock window.

export const PHOENIX_RENT_NOTE = "One-time setup. Pays about 0.04 SOL in account rent.";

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
    toast.error(`${what} failed: ${err.message}`);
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

export async function withdrawPacifica(amount: string): Promise<boolean> {
  if (!(await run(`Withdraw ${amount} USDC from Pacifica`, () => source.pacificaWithdraw(amount)))) return false;
  toast.success(`Withdraw of ${amount} USDC requested`);
  return true;
}

export const PACIFICA_MIN_DEPOSIT = 10;

export async function depositPacifica(amount: string): Promise<boolean> {
  const what = `Deposit ${amount} USDC to Pacifica`;
  let sig = "";
  if (!(await run(what, async () => void (sig = await source.pacificaDeposit(amount))))) return false;
  toast.success(`${what}: confirmed`, { action: { label: "View tx", onClick: () => void openExternal(`https://solscan.io/tx/${sig}`) } });
  return true;
}

export async function activatePhoenix() {
  if (!(await run("Activate Phoenix", () => source.phoenixRegister()))) return;
  useUi.getState().setVenueGate("phoenix", null);
  toast.success("Phoenix activated");
}

export type FundsAsset = "USDC" | "SOL";
export const PHOENIX_FUNDS_NOTE = "USDC withdrawals pay a 0.50 USDC venue fee. Network fee is under 0.001 SOL.";

export async function movePhoenixFunds(direction: "deposit" | "withdraw", asset: FundsAsset, amount: string): Promise<boolean> {
  const what = `${direction === "deposit" ? "Deposit" : "Withdraw"} ${amount} ${asset}`;
  let sig = "";
  if (!(await run(what, async () => void (sig = await source.phoenixFunds(direction, asset, amount))))) return false;
  toast.success(`${what}: confirmed`, { action: { label: "View tx", onClick: () => void openExternal(`https://solscan.io/tx/${sig}`) } });
  return true;
}

export async function approvePacificaKey() {
  if (!(await run("Approve Pacifica trading key", () => source.pacificaBindAgent()))) return;
  useUi.getState().setVenueGate("pacifica", null);
  // key is bound either way; a failed refresh just leaves the old status
  await source.walletStatus().then(setWallet, () => {});
  toast.success("Pacifica trading key approved");
}
