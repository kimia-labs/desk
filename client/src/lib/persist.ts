import { LazyStore } from "@tauri-apps/plugin-store";
import { createJSONStorage, type StateStorage } from "zustand/middleware";

const isTauri = "__TAURI_INTERNALS__" in window;

// One file in the app data dir; localStorage when running in a plain browser (vite dev).
const tauriStore = isTauri ? new LazyStore("desk.json", { autoSave: 200, defaults: {} }) : null;

const storage: StateStorage = tauriStore
  ? {
      getItem: async (key) => (await tauriStore.get<string>(key)) ?? null,
      setItem: (key, value) => tauriStore.set(key, value),
      removeItem: async (key) => {
        await tauriStore.delete(key);
      },
    }
  : localStorage;

export const persistStorage = createJSONStorage(() => storage);

export async function openExternal(url: string) {
  if (!isTauri) {
    window.open(url, "_blank", "noopener");
    return;
  }
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}
