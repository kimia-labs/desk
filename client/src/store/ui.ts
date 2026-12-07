import { create } from "zustand";
import type { MarketRef, Side } from "@/model";
import type { LinkColor } from "@/store/boards";

/** Something asked an Order ticket to prefill (orderbook price click, event card Buy). */
export type TicketIntent = {
  /** tickets on this link group apply it; "none" = every ticket */
  link: LinkColor;
  market?: MarketRef;
  price?: number;
  side?: Side;
  nonce: number;
};

type TouchIdRequest = { reason: string; resolve: (ok: boolean) => void };

type UiStore = {
  commandOpen: boolean;
  widgetPaletteOpen: boolean;
  settingsOpen: boolean;
  ticketIntent: TicketIntent | null;
  touchIdRequest: TouchIdRequest | null;
  unlockedUntil: number;
  set: (patch: Partial<Omit<UiStore, "set" | "sendTicketIntent">>) => void;
  sendTicketIntent: (intent: Omit<TicketIntent, "nonce">) => void;
};

export const useUi = create<UiStore>()((set) => ({
  commandOpen: false,
  widgetPaletteOpen: false,
  settingsOpen: false,
  ticketIntent: null,
  touchIdRequest: null,
  unlockedUntil: 0,
  set: (patch) => set(patch),
  sendTicketIntent: (intent) => set({ ticketIntent: { ...intent, nonce: Date.now() } }),
}));
