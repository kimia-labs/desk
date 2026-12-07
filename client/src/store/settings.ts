import { create } from "zustand";
import { persist } from "zustand/middleware";
import { persistStorage } from "@/lib/persist";

/** "every" = Touch ID per trade; otherwise unlock window in minutes. Wallet & Signing.md */
export type TouchIdFrequency = "every" | "5" | "15" | "60";

type SettingsStore = {
  touchId: TouchIdFrequency;
  confirmOrders: boolean;
  compact: boolean;
  onboarded: boolean;
  sidebarOpen: boolean;
  hiddenVenues: string[];
  /** Jupiter Predict blocks buys from US/KR/AU; mock toggle to see the disabled state */
  geoBlocked: boolean;
  /** Dev: which DataSource drives the app (read at startup; switching reloads) */
  dataSource: "mock" | "rust";
  set: (patch: Partial<Omit<SettingsStore, "set">>) => void;
};

// Sidebar prefs live here, apart from boards: switching/resetting boards never touches them.
export const useSettings = create<SettingsStore>()(
  persist(
    (set) => ({
      touchId: "every",
      confirmOrders: true,
      compact: false,
      onboarded: false,
      sidebarOpen: false,
      hiddenVenues: [],
      geoBlocked: false,
      dataSource: "mock",
      set: (patch) => set(patch),
    }),
    { name: "settings", storage: persistStorage },
  ),
);
