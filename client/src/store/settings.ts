import { create } from "zustand";
import { persist } from "zustand/middleware";
import { DEFAULT_HOTKEYS, type Hotkeys } from "@/lib/hotkeys";
import { persistStorage } from "@/lib/persist";
import type { DataSourceKind } from "@/data/source";

/** "every" = Touch ID per trade; otherwise unlock window in minutes. Wallet & Signing.md.
 *  Cache of the source's SecurityMode (Rust persists it); Settings → Security syncs both. */

/** Ticket size buttons: USD notional or base units of the ticket's market. */
export type SizePresets = { unit: "usd" | "base"; values: number[] };
export const DEFAULT_SIZE_PRESETS: SizePresets = { unit: "usd", values: [100, 500, 1000] };

/** The desktop app has the Rust backend; a plain browser (vite dev) can only run the mock. */
const IN_TAURI = "__TAURI_INTERNALS__" in window;

type SettingsStore = {
  /** Review every order. Off: only orders above largeOrderPct of available get reviewed. */
  confirmOrders: boolean;
  /** Fat-finger guard: review when margin > this % of venue available. 100 = off. Range 5–100. */
  largeOrderPct: number;
  fillSound: boolean;
  /** Blue/orange instead of green/red for --pos/--neg */
  colorblind: boolean;
  compact: boolean;
  /** Privacy: mask balances / PnL amounts (top nav eye) */
  hideBalances: boolean;
  /** Market picker favorites, as market ids */
  favoriteMarkets: string[];
  sizePresets: SizePresets;
  hotkeys: Hotkeys;
  onboarded: boolean;
  /** Which DataSource drives the app (read at startup; switching reloads) */
  dataSource: DataSourceKind;
  /** desk-server base URL, used when dataSource is "server". Empty = build default (serverUrlOr). */
  serverUrl: string;
  set: (patch: Partial<Omit<SettingsStore, "set">>) => void;
};

// App prefs live here, apart from boards: switching/resetting boards never touches them.
export const useSettings = create<SettingsStore>()(
  persist(
    (set) => ({
      confirmOrders: false,
      largeOrderPct: 25,
      fillSound: false,
      colorblind: false,
      compact: false,
      hideBalances: false,
      favoriteMarkets: [],
      sizePresets: DEFAULT_SIZE_PRESETS,
      hotkeys: DEFAULT_HOTKEYS,
      onboarded: false,
      dataSource: IN_TAURI ? "server" : "mock",
      serverUrl: "",
      set: (patch) => set(patch),
    }),
    {
      name: "settings",
      storage: persistStorage,
      // v1: confirmOrders default flipped to false (large-order guard replaces it). v2: sizePresets. v3: hotkeys.
      // v4: older builds saved "mock" after any failed start; the desktop app goes back to Rust.
      // v5: market data via desk-server by default; "rust" (direct) moves to "server".
      // v6: serverUrl "" = build default; the old saved default resets to it.
      version: 6,
      migrate: migrateSettings,
    },
  ),
);

export function migrateSettings(state: unknown, version: number): SettingsStore {
  const s = state as Partial<SettingsStore>;
  const v1 = version < 1 ? { ...s, confirmOrders: false } : s;
  const v2 = version < 2 ? { ...v1, sizePresets: DEFAULT_SIZE_PRESETS } : v1;
  const v3 = version < 3 ? { ...v2, hotkeys: DEFAULT_HOTKEYS } : v2;
  const v4 = version < 4 && IN_TAURI ? { ...v3, dataSource: "rust" as const } : v3;
  const v5 = version < 5 && v4.dataSource === "rust" ? { ...v4, dataSource: "server" as const } : v4;
  const v6 = version < 6 && v5.serverUrl === "http://localhost:8080" ? { ...v5, serverUrl: "" } : v5;
  return { serverUrl: "", ...v6 } as SettingsStore;
}
