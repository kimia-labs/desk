import type { MouseEvent } from "react";
import { toast } from "sonner";
import type { MarketRef, Position } from "@/model";
import { openWidgets, useBoards, type LinkColor, type WidgetInstance } from "@/store/boards";
import { useUi } from "@/store/ui";

/**
 * The colour a position opens on: this widget's own, else the ticket's, else the chart's (Positions starts
 * unlinked, as it spans every market). Null when nothing on the board is linked.
 */
export function linkFor(own: LinkColor, widgets: Pick<WidgetInstance, "type" | "link">[]): Exclude<LinkColor, "none"> | null {
  const of = (type: WidgetInstance["type"]) => widgets.find((w) => w.type === type && w.link !== "none")?.link ?? "none";
  const link = [own, of("order-ticket"), of("chart")].find((l) => l !== "none");
  return (link as Exclude<LinkColor, "none"> | undefined) ?? null;
}

/** The ticket an "add" goes to: one on the widget's colour, else the first. */
export const ticketFor = <T extends Pick<WidgetInstance, "type" | "link">>(own: LinkColor, widgets: T[]): T | undefined => {
  const tickets = widgets.filter((w) => w.type === "order-ticket");
  return tickets.find((t) => own !== "none" && t.link === own) ?? tickets[0];
};

const boardWidgets = () => openWidgets(useBoards.getState());
const refOf = (p: Position): MarketRef => ({ symbol: p.symbol, venue: p.venue });

/** Shows the position's market in every widget of the linked colour. */
export function openMarket(p: Position, own: LinkColor) {
  const link = linkFor(own, boardWidgets());
  if (!link) return void toast.info("Give a chart or a ticket a link colour to open positions there");
  useBoards.getState().setLinkMarket(link, refOf(p));
}

/** Row click, but not one on a button or a menu inside it. */
export const onRowClick = (p: Position, own: LinkColor) => (e: MouseEvent<HTMLTableRowElement>) => {
  const target = e.target as HTMLElement;
  // popovers and dialogs of the row bubble through React, not through the page
  if (e.currentTarget.contains(target) && !target.closest("button, a, input")) openMarket(p, own);
};

/** The ticket on this market, venue and side, with the cursor in its size. */
export function addToPosition(p: Position, own: LinkColor) {
  const ticket = ticketFor(own, boardWidgets());
  if (!ticket) return void toast.info("Add an Order ticket widget to trade");
  useUi.getState().sendTicketIntent({ link: ticket.link, ticketId: ticket.id, market: refOf(p), side: p.side, isOpening: true });
  // the risk box when the ticket sizes by risk
  requestAnimationFrame(() => (document.getElementById(`${ticket.id}-size`) ?? document.getElementById(`${ticket.id}-risk`))?.focus());
}
