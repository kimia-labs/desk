import { create } from "zustand";
import { persist } from "zustand/middleware";
import { DEFAULT_HOTKEYS, type Hotkeys } from "@/lib/hotkeys";
import { persistStorage } from "@/lib/persist";

/** "every" = Touch ID per trade; otherwise unlock window in minutes. Wallet & Signing.md.
 *  Cache of the source's SecurityMode (Rust persists it); Settings → Security syncs both. */
export type TouchIdFrequency = "every" | "5" | "15" | "60";

/** Ticket size buttons: USD notional or base units of the ticket's market. */
export type SizePresets = { unit: "usd" | "base"; values: number[] };
export const DEFAULT_SIZE_PRESETS: SizePresets = { unit: "usd", values: [100, 500, 1000] };

type SettingsStore = {
  touchId: TouchIdFrequency;
  /** Review every order. Off: only orders above largeOrderPct of available get reviewed. */
  confirmOrders: boolean;
  /** Fat-finger guard: review when margin > this % of venue available. 100 = off. Range 5–100. */
  largeOrderPct: number;
  fillSound: boolean;
  /** Blue/orange instead of green/red for --pos/--neg */
  colorblind: boolean;
  compact: boolean;
  sizePresets: SizePresets;
  hotkeys: Hotkeys;
  onboarded: boolean;
  sidebarOpen: boolean;
  hiddenVenues: string[];
  /** Dev: which DataSource drives the app (read at startup; switching reloads) */
  dataSource: "mock" | "rust";
  set: (patch: Partial<Omit<SettingsStore, "set">>) => void;
};

// Sidebar prefs live here, apart from boards: switching/resetting boards never touches them.
export const useSettings = create<SettingsStore>()(
  persist(
    (set) => ({
      touchId: "every",
      confirmOrders: false,
      largeOrderPct: 25,
      fillSound: false,
      colorblind: false,
      compact: false,
      sizePresets: DEFAULT_SIZE_PRESETS,
      hotkeys: DEFAULT_HOTKEYS,
      onboarded: false,
      sidebarOpen: false,
      hiddenVenues: [],
      dataSource: "mock",
      set: (patch) => set(patch),
    }),
    {
      name: "settings",
      storage: persistStorage,
      // v1: confirmOrders default flipped to false (large-order guard replaces it). v2: sizePresets. v3: hotkeys.
      version: 3,
      migrate: (state, version) => {
        const s = state as Partial<SettingsStore>;
        const v1 = version < 1 ? { ...s, confirmOrders: false } : s;
        const v2 = version < 2 ? { ...v1, sizePresets: DEFAULT_SIZE_PRESETS } : v1;
        return (version < 3 ? { ...v2, hotkeys: DEFAULT_HOTKEYS } : v2) as SettingsStore;
      },
    },
  ),
);
