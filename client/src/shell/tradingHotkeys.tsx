import { create } from "zustand";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { actionForCombo, isModalOpen, isNumberField, isTyping, keyCombo, type HotkeyAction } from "@/lib/hotkeys";
import { cancelLastOrder, setBreakevenStop } from "@/lib/quickActions";
import { asksFirst, cancelAllOrders, closePosition, isCancellable, plural, reversePosition } from "@/lib/tradeActions";
import { twapsOf } from "@/lib/venueTwaps";
import type { MarketRef, Position, Venue } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { openWidgets, useBoards, type WidgetInstance } from "@/store/boards";
import { marketLabel } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";

// Trading hotkeys (Settings → Trading): preset orders go through the focused market's Order ticket
// (review guard, Touch ID, one order at a time); close / cancel / reverse confirm first unless that is turned off.

const NO_FOCUSED_MARKET = "Focus a widget with a market first";

type ConfirmRequest = { title: string; description: string; confirmLabel: string; onConfirm: () => void };

/** request outlives open so the dialog keeps its text while closing. */
const useConfirm = create<{ request: ConfirmRequest | null; open: boolean }>()(() => ({ request: null, open: false }));

/** Asks first, or acts at once when `asks` is false. */
const requestConfirm = (request: ConfirmRequest, asks = useSettings.getState().confirmActions) => (asks ? useConfirm.setState({ request, open: true }) : request.onConfirm());

function focusedWidget(): { widget: WidgetInstance; boardWidgets: WidgetInstance[] } | null {
  const boards = useBoards.getState();
  const boardWidgets = openWidgets(boards);
  const widget = boardWidgets.find((w) => w.id === boards.focusedWidgetId);
  return widget ? { widget, boardWidgets } : null;
}

/** Same rule as useWidgetMarket: link group's market, else the widget's own config. */
function focusedMarket(): MarketRef | undefined {
  const widget = focusedWidget()?.widget;
  if (!widget) return undefined;
  const group = widget.link === "none" ? undefined : useBoards.getState().linkGroups[widget.link];
  return group ?? (widget.config.market as MarketRef | undefined);
}

const onMarket = (ref: MarketRef) => (row: { venue: Venue; symbol: string }) =>
  row.symbol === ref.symbol && (ref.venue === "merged" || row.venue === ref.venue);

type TicketOrder = { presetOrder: number } | { isAtBest: true };

function placeInTicket(side: "long" | "short", order: TicketOrder) {
  const focused = focusedWidget();
  if (!focused) return void toast.info(NO_FOCUSED_MARKET);
  const { widget, boardWidgets } = focused;
  const tickets = boardWidgets.filter((w) => w.type === "order-ticket");
  if (tickets.length === 0) return void toast.info("Add an order ticket to trade with hotkeys");
  const ticket = widget.type === "order-ticket" ? widget : tickets.find((t) => widget.link !== "none" && t.link === widget.link);
  if (!ticket) return void toast.info("Link an order ticket to this widget's colour to trade with hotkeys");
  useUi.getState().sendTicketIntent({ link: ticket.link, ticketId: ticket.id, side, ...order });
}

/** The single position on the focused market; toasts and returns null otherwise. */
function focusedPosition(): Position | null {
  const ref = focusedMarket();
  if (!ref) return explain(NO_FOCUSED_MARKET);
  const matches = useAccount.getState().desk?.venues.flatMap((v) => v.positions).filter(onMarket(ref)) ?? [];
  if (matches.length === 0) return explain(`No open ${ref.symbol} position`);
  if (matches.length > 1) return explain(`${ref.symbol} is open on several venues. Focus a single-venue market.`);
  return matches[0];
}

function explain(message: string): null {
  toast.info(message);
  return null;
}

const positionName = (p: Position) => `${marketLabel({ symbol: p.symbol, venue: p.venue })} ${p.side}`;

function confirmClose() {
  const position = focusedPosition();
  if (!position) return;
  const isPrediction = position.kind === "prediction";
  requestConfirm({
    title: `${isPrediction ? "Sell" : "Close"} ${positionName(position)}?`,
    description: isPrediction ? "Sells the whole position at market." : "Reduce-only market close of the whole position.",
    confirmLabel: isPrediction ? "Sell position" : "Close position",
    onConfirm: () => void closePosition(position, 1, "hotkey"),
  }, asksFirst(position));
}

function confirmReverse() {
  const position = focusedPosition();
  if (!position) return;
  if (position.kind !== "perp") return void toast.info("Only perp positions can be reversed");
  const opposite = position.side === "long" ? "short" : "long";
  requestConfirm({
    title: `Reverse ${positionName(position)}?`,
    description: `Closes at market, then opens the same size ${opposite} once the close fills.`,
    confirmLabel: "Reverse position",
    onConfirm: () => void reversePosition(position, "hotkey"),
  }, asksFirst(position));
}

function confirmCancelSymbol() {
  const ref = focusedMarket();
  if (!ref) return void toast.info(NO_FOCUSED_MARKET);
  const { desk } = useAccount.getState();
  const orders = [...(desk?.venues.flatMap((v) => v.openOrders).filter(isCancellable) ?? []), ...twapsOf(desk)].filter(onMarket(ref));
  if (orders.length === 0) return void toast.info(`No open ${ref.symbol} orders`);
  requestConfirm({
    title: `Cancel ${plural(orders.length, `${ref.symbol} order`)}?`,
    description: "Every open order on this market, and TWAPs the venue runs. TP/SL orders stay.",
    confirmLabel: "Cancel orders",
    onConfirm: () => void cancelAllOrders([...new Set(orders.map((o) => o.venue))], ref.symbol, "hotkey"),
  });
}

function confirmPartialClose(fraction: number) {
  const position = focusedPosition();
  if (!position) return;
  requestConfirm({
    title: `Close ${fraction * 100}% of ${positionName(position)}?`,
    description: "Market close of that part of the position.",
    confirmLabel: `Close ${fraction * 100}%`,
    onConfirm: () => void closePosition(position, fraction, "hotkey"),
  }, asksFirst(position));
}

const say = (why: string | null) => why && toast.info(why);

/** One order, as its Cancel button does: no question. */
function cancelLast() {
  const ref = focusedMarket();
  if (!ref) return void toast.info(NO_FOCUSED_MARKET);
  const orders = useAccount.getState().desk?.venues.flatMap((v) => v.openOrders).filter(onMarket(ref)) ?? [];
  void cancelLastOrder(orders, ref.symbol, "hotkey").then(say);
}

function breakeven() {
  const position = focusedPosition();
  if (position) void setBreakevenStop(position, "hotkey").then((why) => why && toast.error(`Stop not moved: ${why}.`));
}

const RUN: Record<HotkeyAction, () => void> = {
  buyPreset1: () => placeInTicket("long", { presetOrder: 0 }),
  buyPreset2: () => placeInTicket("long", { presetOrder: 1 }),
  buyPreset3: () => placeInTicket("long", { presetOrder: 2 }),
  sellPreset1: () => placeInTicket("short", { presetOrder: 0 }),
  sellPreset2: () => placeInTicket("short", { presetOrder: 1 }),
  sellPreset3: () => placeInTicket("short", { presetOrder: 2 }),
  closeFocused: confirmClose,
  cancelFocusedSymbol: confirmCancelSymbol,
  reverseFocused: confirmReverse,
  limitBestBid: () => placeInTicket("long", { isAtBest: true }),
  limitBestAsk: () => placeInTicket("short", { isAtBest: true }),
  cancelLast,
  breakevenStop: breakeven,
  close25: () => confirmPartialClose(0.25),
  close50: () => confirmPartialClose(0.5),
  close75: () => confirmPartialClose(0.75),
};

/** From the keyboard or the command palette. */
export function runTradingHotkey(action: HotkeyAction) {
  if (!canTrade(useAccount.getState().wallet)) return void toast.info("Connect a wallet that can sign to trade");
  RUN[action]();
}

/**
 * No trading while a field has focus. In a number field the key does nothing at all, so say why;
 * in a text field it types a letter ("C" is ⇧C), which needs no message.
 */
export function blockedByTyping(target: EventTarget | null): boolean {
  if (!isTyping(target)) return false;
  if (isNumberField(target)) toast.info("Hotkeys are off while you type. Click outside the field first.", { id: "hotkeys-off" });
  return true;
}

/** Global keydown hook: ignored while typing or with a dialog open. */
export function handleTradingHotkey(e: KeyboardEvent) {
  if (e.repeat || isModalOpen()) return;
  const action = actionForCombo(useSettings.getState().hotkeys, keyCombo(e));
  if (!action || blockedByTyping(e.target)) return;
  e.preventDefault();
  runTradingHotkey(action);
}

const closeConfirm = (open: boolean) => !open && useConfirm.setState({ open: false });

/** Mounted once in App. */
export function TradingHotkeyConfirm() {
  const request = useConfirm((s) => s.request);
  const open = useConfirm((s) => s.open);
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={closeConfirm}
      title={request?.title ?? ""}
      description={request?.description ?? ""}
      confirmLabel={request?.confirmLabel ?? ""}
      onConfirm={() => request?.onConfirm()}
      focusConfirm
    />
  );
}
