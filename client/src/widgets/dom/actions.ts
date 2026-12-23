import { isCancellable } from "@/lib/tradeActions";
import { decimal, minOrderSize, stepDecimals } from "@/lib/trading";
import { marketSlippageBps } from "@/store/settings";
import { VENUE_LABEL, type Market, type OpenOrder, type OrderRequest, type OrderSide, type Position } from "@/model";

// Pure order builders for the DOM click-trader (same wire rules as the CLI: decimal strings on lot / tick).

export type DomFlags = { post: boolean; reduce: boolean };
/** price undefined = market order. */
export type DomOrder = { side: OrderSide; size: number; price?: number; reduce: boolean; post: boolean };

const SIZE_DECIMALS_WITHOUT_LOT = 6;
const LOT_EPSILON = 1e-9;

const sizeStep = (market: Pick<Market, "lot">) => market.lot ?? 10 ** -SIZE_DECIMALS_WITHOUT_LOT;
/** The size exactly as it is sent. */
export const sizeWire = (size: number, market: Pick<Market, "lot">) => decimal(size, stepDecimals(market.lot, SIZE_DECIMALS_WITHOUT_LOT));
const priceWire = (price: number, market: Pick<Market, "tick" | "decimals">) => decimal(price, stepDecimals(market.tick, market.decimals));

/** lots × multiplier floored to the market lot; 0 when invalid. */
export function lotSize(lots: number, multiplier: number, market: Pick<Market, "lot">): number {
  const raw = lots * multiplier;
  if (!(raw > 0)) return 0;
  const step = sizeStep(market);
  return Number((Math.floor(raw / step + LOT_EPSILON) * step).toFixed(stepDecimals(step, SIZE_DECIMALS_WITHOUT_LOT)));
}

/** `price` adds the venue's minimum USD value. */
export const minOrder = (market: Pick<Market, "lot" | "minSize" | "minNotionalUsd">, price = 0) => minOrderSize(market, price, sizeStep(market));

export function toRequest(order: DomOrder, market: Market): OrderRequest {
  const kind: OrderRequest["kind"] =
    order.price === undefined
      ? { type: "market", slippageBps: marketSlippageBps() }
      : { type: "limit", price: priceWire(order.price, market), tif: order.post ? "post_only" : "gtc" };
  return {
    clientId: crypto.randomUUID(),
    symbol: market.symbol,
    side: order.side,
    kind,
    size: { unit: "base", value: sizeWire(order.size, market) },
    reduceOnly: order.reduce,
  };
}

/** "Limit buy 1.5 SOL @ 150.00 · post · reduce on Phoenix" */
export function describeOrder(order: DomOrder, market: Market): string {
  const type = order.price === undefined ? "Market" : "Limit";
  const at = order.price === undefined ? "" : ` @ ${priceWire(order.price, market)}`;
  const flags = [order.price !== undefined && order.post && "post", order.reduce && "reduce"].filter(Boolean).map((f) => ` · ${f}`).join("");
  return `${type} ${order.side} ${sizeWire(order.size, market)} ${market.symbol}${at}${flags} on ${VENUE_LABEL[market.venue]}`;
}

const onMarket = (market: Market) => (row: { venue: string; symbol: string }) => row.venue === market.venue && row.symbol === market.symbol;

/** Own resting priced orders on this market that cancel can remove (no trigger orders, no pending). */
export function ownOrders(orders: OpenOrder[], market: Market): OpenOrder[] {
  return orders.filter(onMarket(market)).filter((o) => isCancellable(o) && o.price !== undefined && o.triggerPrice === undefined);
}

export function perpPosition(positions: Position[], market: Market): Position | undefined {
  return positions.find((p) => p.kind === "perp" && onMarket(market)(p));
}

/** Long positive, short negative. */
export const signedSize = (p: Position | undefined) => (p ? (p.side === "short" ? -p.size : p.size) : 0);
