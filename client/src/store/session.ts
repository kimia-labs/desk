import { create } from "zustand";
import { toast } from "sonner";
import { source } from "@/data/source";
import type { SecurityMode } from "@/model";
import type { ScanState } from "@/overlays/touchId/FingerprintScan";

/** How long the success / failure frame stays before the unlock dialog closes. */
const RESULT_HOLD_MS = 650;
const DEFAULT_MODE: SecurityMode = { mode: "session", minutes: 30 };

type SessionStore = {
  mode: SecurityMode;
  isUnlocked: boolean;
  /** unix ms the session locks at if idle; absent when locked or "until quit" */
  lockAt?: number;
  /** unlock dialog frame; null = dialog closed */
  scan: ScanState | null;
  refresh: () => Promise<void>;
  setMode: (mode: SecurityMode) => Promise<void>;
  /** true when trades may sign: already unlocked, or one Touch ID just unlocked the session */
  ensureUnlocked: () => Promise<boolean>;
  lock: () => Promise<void>;
  cancelUnlock: () => void;
};

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const isCancelled = (e: unknown) => String((e as { message?: string })?.message ?? e).includes("cancelled");

let pendingUnlock: Promise<boolean> | null = null;
let cancelled = false;

export const useSession = create<SessionStore>()((set, get) => ({
  mode: DEFAULT_MODE,
  isUnlocked: false,
  scan: null,

  refresh: async () => {
    const status = await source.sessionStatus().catch(() => null);
    if (status) set({ isUnlocked: status.unlocked, lockAt: status.lockAt });
  },

  setMode: async (mode) => {
    await source.securitySet(mode);
    set({ mode });
    await get().refresh();
  },

  ensureUnlocked: () => {
    if (get().isUnlocked) {
      source.sessionActivity().catch(() => {});
      return Promise.resolve(true);
    }
    pendingUnlock ??= unlockWithAnimation().finally(() => (pendingUnlock = null));
    return pendingUnlock;
  },

  lock: async () => {
    await source.lockSession();
    set({ isUnlocked: false, lockAt: undefined });
  },

  cancelUnlock: () => {
    cancelled = true;
    set({ scan: null });
  },
}));

async function unlockWithAnimation(): Promise<boolean> {
  cancelled = false;
  useSession.setState({ scan: "scanning" });
  try {
    await source.unlockSession();
  } catch (e) {
    if (!cancelled) await showResult("failed");
    if (!isCancelled(e)) toast.error(`Unlock failed: ${String((e as { message?: string })?.message ?? e)}`);
    return false;
  }
  await useSession.getState().refresh();
  if (cancelled) return false;
  await showResult("success");
  return true;
}

async function showResult(scan: ScanState) {
  useSession.setState({ scan });
  await wait(RESULT_HOLD_MS);
  useSession.setState({ scan: null });
}

/** Loads mode + lock state from the started source and follows its lock events. Returns unsubscribe. */
export function attachSession(): () => void {
  source.securityGet().then((mode) => useSession.setState({ mode }), () => {});
  useSession.getState().refresh();
  return source.onSessionLocked(() => useSession.setState({ isUnlocked: false, lockAt: undefined }));
}
