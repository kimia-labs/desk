import { LazyStore } from "@tauri-apps/plugin-store";
import { createJSONStorage, type StateStorage } from "zustand/middleware";

const isTauri = "__TAURI_INTERNALS__" in window;

// One file in the app data dir; localStorage when running in a plain browser (vite dev).
const tauriStore = isTauri ? new LazyStore("desk.json", { autoSave: 200, defaults: {} }) : null;

/** `next`, with every part that equals `prev` kept as the same object: only what another window changed renders again. */
export function keepSame<T>(prev: unknown, next: T): T {
  if (Object.is(prev, next)) return next;
  if (typeof prev !== "object" || typeof next !== "object" || !prev || !next || Array.isArray(prev) !== Array.isArray(next)) return next;
  const [a, b] = [prev as Record<string, unknown>, next as Record<string, unknown>];
  const keys = Object.keys(b);
  const kept = keys.map((k) => [k, keepSame(a[k], b[k])] as const);
  if (keys.length === Object.keys(a).length && kept.every(([k, v]) => k in a && Object.is(v, a[k]))) return prev as T;
  return (Array.isArray(next) ? kept.map(([, v]) => v) : Object.fromEntries(kept)) as T;
}

/** Tells another window's save from the echo of our own. Every save comes back to every window, in the order the file took them. */
export function createEchoes() {
  const own = new Map<string, string[]>();
  return {
    wrote: (key: string, value: string) => void own.set(key, [...(own.get(key) ?? []), value]),
    failed: (key: string, value: string) => void own.set(key, (own.get(key) ?? []).filter((v) => v !== value)),
    /** True for a save to take over. One of ours still on its way lands after it, so the file ends on ours. */
    isForeign(key: string, value: string) {
      const waiting = own.get(key) ?? [];
      const at = waiting.indexOf(value);
      if (at >= 0) own.set(key, waiting.slice(at + 1));
      return at < 0 && waiting.length === 0;
    },
  };
}

/** On while this window follows the others. */
let echoes: ReturnType<typeof createEchoes> | null = null;
/** Another window's save while its store reads it in: read at once, so nothing can change in between. */
let incoming: { key: string; value: string } | null = null;

const storage: StateStorage = tauriStore
  ? {
      getItem: (key) => (incoming?.key === key ? incoming.value : tauriStore.get<string>(key).then((v) => v ?? null)),
      setItem: (key, value) => {
        echoes?.wrote(key, value);
        return tauriStore.set(key, value).catch((e) => {
          echoes?.failed(key, value);
          throw e;
        });
      },
      removeItem: async (key) => {
        await tauriStore.delete(key);
      },
    }
  : localStorage;

export const persistStorage = createJSONStorage(() => storage);

type SavedStore = { persist: { getOptions: () => { name?: string }; rehydrate: () => Promise<void> | void } };

/** Loads what another window saves into these stores. Returns stop. */
export function followOtherWindows(stores: SavedStore[]): () => void {
  const take = (key: string, value: string) => {
    const store = stores.find((s) => s.persist.getOptions().name === key);
    if (!store) return;
    incoming = { key, value };
    try {
      void store.persist.rehydrate();
    } finally {
      incoming = null;
    }
  };
  if (!tauriStore) {
    // the browser tells only the other windows
    const onStorage = (e: StorageEvent) => e.key && e.newValue && take(e.key, e.newValue);
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }
  const mine = (echoes = createEchoes());
  const off = tauriStore.onChange<string>((key, value) => {
    if (value !== undefined && mine.isForeign(key, value)) take(key, value);
  });
  off.catch((e) => console.error("other windows' changes won't show here", e));
  return () => {
    if (echoes === mine) echoes = null;
    void off.then((stop) => stop(), () => {});
  };
}

export async function openExternal(url: string) {
  if (!isTauri) {
    window.open(url, "_blank", "noopener");
    return;
  }
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}
