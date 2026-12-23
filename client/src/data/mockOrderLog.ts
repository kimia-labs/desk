import type { OrderAction, OrderFrom, OrderLogEntry } from "@/gen";
import type { OrderAnswer, OrderRequest, Venue } from "@/model";
import { toErrorDto, type DataSource } from "./source";

type Line = Pick<OrderLogEntry, "venue" | "action" | "what"> & { from?: OrderFrom; symbol?: string; clientId?: string };

const inWords = (r: OrderRequest) => {
  const price = r.kind.type === "limit" ? r.kind.price : "market";
  return `${r.side} ${r.size.unit === "usd" ? "$" : ""}${r.size.value} at ${price}${r.reduceOnly ? ", only closes" : ""}`;
};

/** The order log Rust keeps (order_log.rs), for the browser preview: in memory, lost on reload. */
export function orderLog(source: DataSource, wallet: () => string | null): Pick<DataSource, "placeOrder" | "cancelOrder" | "cancelAll" | "setPositionTpsl" | "spotSwap" | "orderLog"> {
  const entries: OrderLogEntry[] = [];
  const { placeOrder, cancelOrder, cancelAll, setPositionTpsl, spotSwap } = source;
  async function logged<T>({ from = "desk", symbol, clientId, ...line }: Line, run: () => Promise<T>, said: (r: T) => Partial<OrderLogEntry>): Promise<T> {
    const at = Date.now();
    const entry: OrderLogEntry = { ...line, id: crypto.randomUUID(), at, from, wallet: wallet(), symbol: symbol ?? null, clientId: clientId ?? null, outcome: "sent", answer: null, venueOrderId: null, txSignature: null, latencyMs: null };
    entries.unshift(entry);
    try {
      const result = await run();
      Object.assign(entry, { outcome: "accepted", latencyMs: Date.now() - at }, said(result));
      return result;
    } catch (e) {
      const err = toErrorDto(e);
      Object.assign(entry, { outcome: err.kind === "unknown" ? "unknown" : "refused", answer: err.message, latencyMs: Date.now() - at });
      throw e;
    }
  }
  const answer = (r: OrderAnswer) => ({ answer: r.filledSize > 0 ? `${r.status}, ${r.filledSize} filled at ${r.avgPrice}` : r.status, venueOrderId: r.venueOrderId, txSignature: r.txSignature });
  const line = (venue: Venue, action: OrderAction, what: string, from?: OrderFrom) => ({ venue, action, what, from });
  return {
    placeOrder: (venue, req, from) => logged({ ...line(venue, "place", inWords(req), from), symbol: req.symbol, clientId: req.clientId }, () => placeOrder(venue, req, from), answer),
    cancelOrder: (venue, symbol, id, from) => logged({ ...line(venue, "cancel", `order ${id}`, from), symbol }, () => cancelOrder(venue, symbol, id, from), () => ({ venueOrderId: id })),
    cancelAll: (venue, symbol, from) => logged({ ...line(venue, "cancel_all", "all open orders", from), symbol }, () => cancelAll(venue, symbol, from), (n) => ({ answer: `${n} cancelled` })),
    setPositionTpsl: (venue, symbol, side, tp, sl, from) => {
      const legs = [tp && `take-profit ${tp.triggerPrice}`, sl && `stop-loss ${sl.triggerPrice}`].filter(Boolean).join(", ");
      return logged({ ...line(venue, "set_stops", `${side}: ${legs}`, from), symbol }, () => setPositionTpsl(venue, symbol, side, tp, sl, from), () => ({}));
    },
    spotSwap: (quoteId, fee, refuse, from) => logged({ ...line("solana", "swap", "swap", from), clientId: quoteId }, () => spotSwap(quoteId, fee, refuse, from), answer),
    orderLog: async () => entries.map((e) => ({ ...e })),
  };
}
