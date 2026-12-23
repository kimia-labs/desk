import type { OrderAction, OrderFrom, OrderLogEntry, OrderOutcomeKind } from "@/gen";
import { cell } from "@/lib/tradesCsv";
import { VENUE_LABEL } from "@/model";

export const FROM_LABEL: Record<OrderFrom, string> = {
  desk: "Desk",
  ticket: "Ticket",
  quick_buy: "Quick buy",
  hotkey: "Hotkey",
  chart: "Chart",
  ladder: "Ladder",
  positions: "Positions",
  orders: "Open orders",
  panic: "Panic",
  cli: "Command line",
  algo: "Algo",
  pair: "Pair",
  strategy: "Strategy",
  loss_limit: "Loss limit",
  stop_guard: "Stop guard",
  copy: "Copy trading",
  spot_order: "Spot order",
  telegram: "Telegram",
};

export const ACTION_LABEL: Record<OrderAction, string> = { place: "Order", swap: "Swap", cancel: "Cancel", move: "Move", cancel_all: "Cancel all", set_stops: "Set TP/SL", check: "Check" };

export const OUTCOME_LABEL: Record<OrderOutcomeKind, string> = { sent: "No answer yet", accepted: "Accepted", refused: "Refused", unknown: "Not confirmed" };

/** `wallet` undefined: every wallet. */
export type LogFilter = { wallet?: string; venue: string; from: string; outcome: string };

export const filterLog = (log: OrderLogEntry[], f: LogFilter) =>
  log.filter((e) => (f.wallet === undefined || e.wallet === f.wallet) && (f.venue === "all" || e.venue === f.venue) && (f.from === "all" || e.from === f.from) && (f.outcome === "all" || e.outcome === f.outcome));

const COLUMNS = ["time_utc", "wallet", "venue", "from", "action", "symbol", "order", "outcome", "answer", "latency_ms", "venue_order_id", "client_id", "tx_signature"];

export function orderLogCsv(log: OrderLogEntry[]): string {
  const lines = log.map((e) => [new Date(e.at).toISOString(), e.wallet, VENUE_LABEL[e.venue], FROM_LABEL[e.from], ACTION_LABEL[e.action], e.symbol, e.what, OUTCOME_LABEL[e.outcome], e.answer, e.latencyMs, e.venueOrderId, e.clientId, e.txSignature]);
  return [COLUMNS, ...lines].map((line) => `${line.map((v) => cell(v ?? undefined)).join(",")}\r\n`).join("");
}
