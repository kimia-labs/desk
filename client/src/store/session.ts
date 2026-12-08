import { create } from "zustand";
import { source } from "@/data/source";
import type { SecurityMode } from "@/model";

const DEFAULT_MODE: SecurityMode = { mode: "session", minutes: 30 };

type SessionStore = {
  mode: SecurityMode;
  isUnlocked: boolean;
  /** unix ms the session locks at if idle; absent when locked or "until quit" */
  lockAt?: number;
  /** unlock dialog open */
  isUnlocking: boolean;
  refresh: () => Promise<void>;
  setMode: (mode: SecurityMode) => Promise<void>;
  /** true when trades may sign: already unlocked, or the unlock dialog just unlocked the session */
  ensureUnlocked: () => Promise<boolean>;
  /** the unlock dialog's result: closes it and settles ensureUnlocked */
  finishUnlock: (ok: boolean) => Promise<void>;
  lock: () => Promise<void>;
};

let pendingUnlock: Promise<boolean> | null = null;
let settleUnlock: ((ok: boolean) => void) | null = null;

export const useSession = create<SessionStore>()((set, get) => ({
  mode: DEFAULT_MODE,
  isUnlocked: false,
  isUnlocking: false,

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
    pendingUnlock ??= new Promise<boolean>((resolve) => {
      settleUnlock = resolve;
      set({ isUnlocking: true });
    });
    return pendingUnlock;
  },

  finishUnlock: async (ok) => {
    set({ isUnlocking: false });
    if (ok) await get().refresh();
    settleUnlock?.(ok);
    settleUnlock = null;
    pendingUnlock = null;
  },

  lock: async () => {
    await source.lockSession();
    set({ isUnlocked: false, lockAt: undefined });
  },
}));

/** Loads mode + lock state from the started source and follows its lock events. Returns unsubscribe. */
export function attachSession(): () => void {
  source.securityGet().then((mode) => useSession.setState({ mode }), () => {});
  useSession.getState().refresh();
  return source.onSessionLocked(() => useSession.setState({ isUnlocked: false, lockAt: undefined }));
}
