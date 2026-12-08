import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { confirmWith } from "@/lib/sensitive";
import type { WalletStatus } from "@/model";
import { setWallet, useAccount } from "@/store/account";

/** Runs a source command, toasting its ErrorDto on failure. */
export async function attempt<T>(run: () => Promise<T>): Promise<T | undefined> {
  try {
    return await run();
  } catch (e) {
    toast.error(toErrorDto(e).message);
  }
}

async function applyStatus(run: () => Promise<WalletStatus>): Promise<boolean> {
  const status = await attempt(run);
  if (status) setWallet(status);
  return !!status;
}

/** Keeps the key stored (status.saved); reconnectWallet brings the same wallet back. */
export const disconnectWallet = () => applyStatus(() => source.walletDisconnect());

// walletCreate reconnects a disconnected wallet without reading the password (signing still asks
// later). With nothing saved, "" fails the length rule instead of making a new wallet.
export const reconnectWallet = () => applyStatus(async () => (await source.walletCreate("", false)).status);

const holdsKey = (w: WalletStatus) => w.kind === "key" || w.savedKind === "key";

/** Deletes the key for good after Touch ID or the password (watch-only: no proof needed). */
export async function removeWallet(): Promise<boolean> {
  if (!holdsKey(useAccount.getState().wallet)) return applyStatus(() => source.walletDelete());
  const done = await confirmWith("Delete this wallet's key forever", (password) => source.walletDelete(password));
  if (done) setWallet(done.value);
  return done !== null;
}

/** Key export after Touch ID or the password; undefined if cancelled. */
export async function exportSecret(): Promise<string | undefined> {
  return (await confirmWith("Show your secret key", (password) => source.walletExport(password)))?.value;
}
