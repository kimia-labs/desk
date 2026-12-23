import { create } from "zustand";
import type { MarketRef, Side, Venue, WalletInfo } from "@/model";
import type { LinkColor } from "@/store/boards";
import type { SettingsSectionId } from "@/overlays/settings/sections";

/** Something asked an Order ticket to prefill (orderbook price click, event card Buy). */
export type TicketIntent = {
  /** tickets on this link group apply it; "none" = unlinked tickets only */
  link: LinkColor;
  market?: MarketRef;
  price?: number;
  /** a chart pick: in Click mode it places the order; any other price only fills in the field */
  canPlace?: boolean;
  /** `price` is a stop entry's trigger, not a limit */
  isStop?: boolean;
  side?: Side;
  /** only this ticket applies it (overrides link matching) */
  ticketId?: string;
  /** trading hotkey: market order at size preset N (0-based) through the ticket's normal submit */
  presetOrder?: number;
  /** trading hotkey: post-only limit of the ticket's size at the best bid (long) or best ask (short) */
  isAtBest?: boolean;
  /** adds to a position: reduce-only would block it, so it is switched off */
  isOpening?: boolean;
  nonce: number;
};

/** A price the chart designer draws for the ticket's order. */
export type DesignerLevel = "entry" | "limit" | "tp" | "sl" | "from" | "to";

/**
 * The ticket's order as the chart designer draws it (ui-brief-3 §7). Only the ticket writes it,
 * derived from its own inputs; the chart reads it and asks for changes through `designerCommand`.
 */
export type DesignerDraft = {
  ticketId: string;
  marketId: string;
  isLong: boolean;
  /** "Long 0.5 SOL" */
  label: string;
  /** why the ticket can't send it yet */
  reason: string | null;
  levels: Partial<Record<DesignerLevel, number>>;
  /** levels the user may drag (market entries are locked) */
  draggable: DesignerLevel[];
  rungs: number[];
};

/** Chart → ticket: click to place, drag a level, send through the ticket's submit, or discard. */
export type DesignerRequest =
  | { kind: "place"; price: number; last: number }
  | { kind: "move"; level: DesignerLevel; price: number }
  | { kind: "submit" }
  | { kind: "discard" };
export type DesignerCommand = DesignerRequest & { ticketId: string; nonce: number };


/** What a venue said it won't do for us this session (from order errors). */
export type VenueGate = "geo_blocked" | "not_onboarded" | "beta_required";

/** Main column: the active board, or the full Portfolio page (balance chip). */
export type MainView = "board" | "portfolio";

type UiStore = {
  view: MainView;
  /** Chart order designer: click the chart to draw the ticket's order (ui-brief-3 §7) */
  designerMode: boolean;
  designerDraft: DesignerDraft | null;
  designerCommand: DesignerCommand | null;
  commandOpen: boolean;
  widgetPaletteOpen: boolean;
  settingsOpen: boolean;
  /** section Settings opens on */
  settingsSection: SettingsSectionId;
  ticketIntent: TicketIntent | null;
  venueGates: Partial<Record<Venue, VenueGate>>;
  /** Open deposit/withdraw dialog (one app-wide, mounted in App). */
  funds: FundsRequest | null;
  /** The send dialog (mounted in App). */
  sendOpen: boolean;
  /** Wallet to use once the user agrees to pause this one's algos. */
  pauseToSwitch: WalletInfo | null;
  set: (patch: Partial<Omit<UiStore, "set" | "sendTicketIntent" | "sendDesignerCommand" | "setVenueGate">>) => void;
  sendTicketIntent: (intent: Omit<TicketIntent, "nonce">) => void;
  sendDesignerCommand: (ticketId: string, request: DesignerRequest) => void;
  setVenueGate: (venue: Venue, gate: VenueGate | null) => void;
};

export const useUi = create<UiStore>()((set) => ({
  view: "board",
  designerMode: false,
  designerDraft: null,
  designerCommand: null,
  commandOpen: false,
  widgetPaletteOpen: false,
  settingsOpen: false,
  settingsSection: "general",
  ticketIntent: null,
  venueGates: {},
  funds: null,
  sendOpen: false,
  pauseToSwitch: null,
  set: (patch) => set(patch),
  sendTicketIntent: (intent) => set({ ticketIntent: { ...intent, nonce: Date.now() } }),
  // counter, not Date.now(): two drags can land in the same millisecond
  sendDesignerCommand: (ticketId, request) =>
    set((s) => ({ designerCommand: { ...request, ticketId, nonce: (s.designerCommand?.nonce ?? 0) + 1 } })),
  setVenueGate: (venue, gate) => set((s) => ({ venueGates: { ...s.venueGates, [venue]: gate ?? undefined } })),
}));

export const openSettings = (section: SettingsSectionId = "general") =>
  useUi.getState().set({ settingsOpen: true, settingsSection: section });

export type FundsVenue = "phoenix" | "pacifica";
/** Venues Desk can deposit to and withdraw from. */
export const hasFunds = (venue: Venue): venue is FundsVenue => venue === "phoenix" || venue === "pacifica";
export type FundsDirection = "deposit" | "withdraw";
export type FundsRequest = { venue: FundsVenue; direction: FundsDirection };

/** Opens the dialog that sends funds out of the wallet. */
export const openSend = () => useUi.getState().set({ sendOpen: true });

/** Opens the portfolio with one of its sections in view. */
export function openPortfolioAt(id: string) {
  useUi.getState().set({ view: "portfolio" });
  // the page has to be there first
  setTimeout(() => document.getElementById(id)?.scrollIntoView({ block: "start" }), 50);
}

/** Opens the deposit/withdraw dialog from anywhere (ticket, portfolio, settings). */
export const openFunds = (venue: FundsVenue, direction: FundsDirection) => useUi.getState().set({ funds: { venue, direction } });
