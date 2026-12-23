import { create } from "zustand";
import { persist } from "zustand/middleware";
import { DEFAULT_HOTKEYS, HOTKEY_ACTIONS, type Hotkeys } from "@/lib/hotkeys";
import { persistStorage } from "@/lib/persist";
import { DEFAULT_SLIPPAGE_BPS, slippageInRange } from "@/lib/trading";
import type { DataSourceKind } from "@/data/source";
import type { PhoenixFee, PriorityFee, SpotMoney } from "@/gen";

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
  /** Ask before a close, a cancel, a reverse or a moved stop. The typing-slip guards always ask. */
  confirmActions: boolean;
  /** Perp market orders: most the fill may be worse than the price (ticket, DOM, closes, hotkeys, CLI) */
  maxSlippageBps: number;
  /** Fat-finger guard: review when margin > this % of venue available. 100 = off. Range 5–100. */
  largeOrderPct: number;
  fillSound: boolean;
  /** Blue/orange instead of green/red for --pos/--neg */
  colorblind: boolean;
  compact: boolean;
  /** Privacy: mask balances / PnL amounts (top nav More menu) */
  hideBalances: boolean;
  /** Market picker favorites, as market ids */
  favoriteMarkets: string[];
  sizePresets: SizePresets;
  /** Spot swaps: most the fill may fall short of the quote */
  spotSlippageBps: number;
  spotFee: PriorityFee;
  /** What ticket buys pay with and sells pay out */
  spotMoney: SpotMoney;
  /** Highest network fee for Phoenix orders */
  phoenixFee: PhoenixFee;
  /** One-click buy amount on feed rows; null = off, no button */
  quickBuyUsd: number | null;
  hotkeys: Hotkeys;
  onboarded: boolean;
  /** The first trade guide above the board */
  showGuide: boolean;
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
      confirmActions: true,
      maxSlippageBps: DEFAULT_SLIPPAGE_BPS,
      largeOrderPct: 25,
      fillSound: false,
      colorblind: false,
      compact: false,
      hideBalances: false,
      favoriteMarkets: [],
      sizePresets: DEFAULT_SIZE_PRESETS,
      spotSlippageBps: 50,
      spotFee: { level: "auto", maxLamports: 2_000_000 },
      spotMoney: "usdc",
      phoenixFee: "normal",
      quickBuyUsd: null,
      hotkeys: DEFAULT_HOTKEYS,
      onboarded: false,
      showGuide: true,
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
      // v7: new hotkeys start without keys, so no combo someone uses for something else starts to trade.
      // showGuide too: who already uses Desk has to ask for it.
      version: 7,
      migrate: migrateSettings,
    },
  ),
);

// a function, not a const: the browser reads saved settings while the store above is being made
function withNewActions(saved: Partial<Hotkeys>): Hotkeys {
  return Object.fromEntries(HOTKEY_ACTIONS.map((a) => [a, saved[a] ?? ""])) as Hotkeys;
}

/** The slippage cap a market order is sent with. */
export const marketSlippageBps = () => slippageInRange(useSettings.getState().maxSlippageBps);

export function migrateSettings(state: unknown, version: number): SettingsStore {
  const s = state as Partial<SettingsStore>;
  const v1 = version < 1 ? { ...s, confirmOrders: false } : s;
  const v2 = version < 2 ? { ...v1, sizePresets: DEFAULT_SIZE_PRESETS } : v1;
  const v3 = version < 3 ? { ...v2, hotkeys: DEFAULT_HOTKEYS } : v2;
  const v4 = version < 4 && IN_TAURI ? { ...v3, dataSource: "rust" as const } : v3;
  const v5 = version < 5 && v4.dataSource === "rust" ? { ...v4, dataSource: "server" as const } : v4;
  const v6 = version < 6 && v5.serverUrl === "http://localhost:8080" ? { ...v5, serverUrl: "" } : v5;
  const v7 = version < 7 ? { ...v6, showGuide: !v6.onboarded, ...(v6.hotkeys && { hotkeys: withNewActions(v6.hotkeys) }) } : v6;
  return { serverUrl: "", ...v7 } as SettingsStore;
}
