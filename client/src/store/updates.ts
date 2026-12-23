import { toast } from "sonner";
import { create } from "zustand";
import { source, toErrorDto } from "@/data/source";
import type { UpdateStatus } from "@/gen";
import { openSettings } from "@/store/ui";

/** Last answer of the updater; null until asked. */
export const useUpdates = create<{ status: UpdateStatus | null; isBusy: boolean }>()(() => ({ status: null, isBusy: false }));

/** Asks for a newer version. Never downloads or installs anything. Rejects when it can't tell. */
export async function checkForUpdate(): Promise<UpdateStatus> {
  const status = await source.updateCheck();
  useUpdates.setState({ status });
  return status;
}

/** Once per launch: a toast if there is one. Offline stays quiet; Settings shows why when asked. */
export async function announceUpdate(): Promise<void> {
  const status = await checkForUpdate().catch(() => null);
  if (!status?.available) return;
  toast.info(`Desk ${status.available.version} is available`, {
    duration: 15_000,
    action: { label: "See what's new", onClick: () => openSettings("general") },
  });
}

/** On the user's click only. Desk restarts itself when it worked. */
export async function installUpdate(version: string): Promise<void> {
  if (useUpdates.getState().isBusy) return;
  useUpdates.setState({ isBusy: true });
  try {
    await source.updateInstall(version);
    await checkForUpdate();
  } catch (e) {
    toast.error("Not updated", { description: toErrorDto(e).message });
  } finally {
    useUpdates.setState({ isBusy: false });
  }
}
