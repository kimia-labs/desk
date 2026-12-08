import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { authorize } from "@/lib/touchId";
import type { WalletStatus } from "@/model";
import { setWallet } from "@/store/account";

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

/** Keeps the key in the Keychain (status.saved); reconnectWallet brings the same wallet back. */
export const disconnectWallet = () => applyStatus(() => source.walletDisconnect());

/** walletCreate reconnects the saved Keychain wallet instead of making a new one. */
export const reconnectWallet = () => applyStatus(() => source.walletCreate());

/** Deletes the key from the Keychain for good. */
export const removeWallet = () => applyStatus(() => source.walletDelete());

/** Key export always asks for Touch ID, whatever the unlock window. */
export async function exportSecret(): Promise<string | undefined> {
  if (!(await authorize("Export secret key", { always: true }))) return;
  return attempt(() => source.walletExport());
}
