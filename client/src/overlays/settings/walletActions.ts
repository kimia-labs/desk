import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { confirmWith } from "@/lib/sensitive";
import type { WalletInfo, WalletStatus } from "@/model";
import { setWallet, useAccount } from "@/store/account";
import { useUi } from "@/store/ui";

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

/** Uses another wallet; with algos running, SwitchWalletDialog asks to pause them first. */
export async function switchWallet(to: WalletInfo, pause = false): Promise<void> {
  try {
    setWallet(await source.walletSwitch(to.id, pause));
    toast.success(`Using ${to.name}`);
  } catch (e) {
    const err = toErrorDto(e);
    if (err.code === "algos_running" && !pause) useUi.getState().set({ pauseToSwitch: to });
    else toast.error(err.message);
  }
}

export const renameWallet = (id: string, name: string) => applyStatus(() => source.walletRename(id, name));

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

/** Copies the key to the clipboard after Touch ID or the password; false if cancelled. */
export const copySecret = async () =>
  (await confirmWith("Copy your secret key", (password) => source.walletExport(password))) !== null;

/** The user saved the copied key. A copy alone is no backup: the clipboard is cleared. */
export async function confirmSaved(): Promise<void> {
  if (useAccount.getState().wallet.wallets.some((w) => w.active && w.needsBackup)) {
    await applyStatus(() => source.walletPhraseConfirmed());
  }
}
