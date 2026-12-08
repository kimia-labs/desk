import { create } from "zustand";
import type { MarketRef, Side, Venue } from "@/model";
import type { LinkColor } from "@/store/boards";

/** Something asked an Order ticket to prefill (orderbook price click, event card Buy). */
export type TicketIntent = {
  /** tickets on this link group apply it; "none" = unlinked tickets only */
  link: LinkColor;
  market?: MarketRef;
  price?: number;
  side?: Side;
  /** only this ticket applies it (overrides link matching) */
  ticketId?: string;
  /** trading hotkey: market order at size preset N (0-based) through the ticket's normal submit */
  presetOrder?: number;
  nonce: number;
};

type TouchIdRequest = { reason: string; resolve: (ok: boolean) => void };

/** What a venue said it won't do for us this session (from order errors). */
export type VenueGate = "geo_blocked" | "not_onboarded" | "beta_required";

type UiStore = {
  commandOpen: boolean;
  widgetPaletteOpen: boolean;
  settingsOpen: boolean;
  ticketIntent: TicketIntent | null;
  touchIdRequest: TouchIdRequest | null;
  unlockedUntil: number;
  venueGates: Partial<Record<Venue, VenueGate>>;
  set: (patch: Partial<Omit<UiStore, "set" | "sendTicketIntent" | "setVenueGate">>) => void;
  sendTicketIntent: (intent: Omit<TicketIntent, "nonce">) => void;
  setVenueGate: (venue: Venue, gate: VenueGate | null) => void;
};

export const useUi = create<UiStore>()((set) => ({
  commandOpen: false,
  widgetPaletteOpen: false,
  settingsOpen: false,
  ticketIntent: null,
  touchIdRequest: null,
  unlockedUntil: 0,
  venueGates: {},
  set: (patch) => set(patch),
  sendTicketIntent: (intent) => set({ ticketIntent: { ...intent, nonce: Date.now() } }),
  setVenueGate: (venue, gate) => set((s) => ({ venueGates: { ...s.venueGates, [venue]: gate ?? undefined } })),
}));
