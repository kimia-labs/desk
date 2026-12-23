import { toast } from "sonner";
import { toErrorDto } from "@/data/source";
import type { OrderFrom } from "@/gen";
import { formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { approved } from "@/lib/tradeActions";
import { decimal, heldLeverage, needsReview, orderOutcome, priceError, priceWarning, sizeError, stepDecimals, validateTpsl } from "@/lib/trading";
import { VENUE_LABEL, type Market, type OpenOrder, type OrderRequest, type TpSl } from "@/model";
import { useAccount } from "@/store/account";
import { sendMove } from "@/store/journal";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";

// Moving a resting order to a new price and / or size: a drag on the chart or an edit in the orders
// list. Rust swaps the two orders (one step where the venue has it); an unknown outcome is never retried.

export type OrderChange = { price?: number; size?: number };
type Sizing = Pick<Market, "tick" | "decimals" | "lot">;
/** The other side of the book (what a taker pays now), or the last price; 0 = none. */
export type Quote = { taker: number; last: number };

const SIZE_DECIMALS_WITHOUT_LOT = 6;
const priceText = (price: number, m: Sizing) => decimal(price, stepDecimals(m.tick, m.decimals));
const sizeText = (size: number, m: Sizing) => decimal(size, stepDecimals(m.lot, SIZE_DECIMALS_WITHOUT_LOT));

/** A trigger that opens a position (its price is the trigger); TP/SL rows move with their position. */
export const isStopEntry = (o: OpenOrder) => o.triggerPrice !== undefined && !o.reduceOnly;
/** The price a move changes. */
export const movedPrice = (o: OpenOrder) => (isStopEntry(o) ? o.triggerPrice : o.price);

export function quoteFor(order: OpenOrder): Quote {
  const { books, tickers } = useMarket.getState();
  const id = `${order.venue}:${order.symbol}`;
  const last = tickers[id]?.last ?? 0;
  return { taker: (order.side === "buy" ? books[id]?.asks : books[id]?.bids)?.[0]?.price ?? last, last };
}

/** Why the order can't be moved like this, else null: its replacement must be valid and keep everything it was sent with. */
export function moveBlock(order: OpenOrder, change: OrderChange, market: Sizing, quote: Quote): string | null {
  const { side, terms, venue } = order;
  if (!terms) return `${VENUE_LABEL[venue]} doesn't show if this order is post-only or has a stop-loss. Cancel it and place a new one`;
  const price = change.price ?? movedPrice(order) ?? 0;
  const offTick = change.price === undefined ? null : priceError(price, market.tick);
  if (offTick) return offTick;
  const offLot = change.size === undefined ? null : sizeError(change.size, { minOrder: market.lot ?? 0, lot: market.lot, symbol: order.symbol });
  if (offLot || (change.size !== undefined && !(change.size > 0))) return offLot ?? "Size must be above 0";
  const isPast = (level: number) => (side === "buy" ? price >= level : price <= level);
  if (isStopEntry(order)) {
    if (quote.last > 0 && !isPast(quote.last)) return "The stop would trigger at once";
  } else if (terms.postOnly && quote.taker > 0 && isPast(quote.taker)) return "A post-only order can't fill at once";
  const leg = (l?: TpSl | null) => (l ? { trigger: Number(l.triggerPrice) } : undefined);
  const errors = validateTpsl({ entry: price, side: side === "buy" ? "long" : "short", takeProfit: leg(terms.takeProfit), stopLoss: leg(terms.stopLoss) });
  return errors.stopLoss ?? errors.takeProfit ?? null;
}

/** Same side and terms at the new price and size, new clientId. A stop's limit keeps its distance to the trigger. */
export function replacementOrder(order: OpenOrder, change: OrderChange, market: Sizing): OrderRequest {
  const price = change.price ?? movedPrice(order) ?? 0;
  const { triggerPrice } = order;
  const kind: OrderRequest["kind"] = isStopEntry(order)
    ? { type: "stop", triggerPrice: priceText(price, market), limitPrice: order.price === undefined ? null : priceText(order.price + price - triggerPrice!, market) }
    : { type: "limit", price: priceText(price, market), tif: order.terms?.postOnly ? "post_only" : "gtc" };
  return {
    clientId: crypto.randomUUID(),
    symbol: order.symbol,
    side: order.side,
    kind,
    size: { unit: "base", value: sizeText(change.size ?? order.size, market) },
    reduceOnly: order.reduceOnly,
    takeProfit: order.terms?.takeProfit,
    stopLoss: order.terms?.stopLoss,
  };
}

export type MoveGuard = { quote: Quote; available?: number; leverage: number; settings: { largeOrderPct: number; confirmActions: boolean } };

/** Why this move asks first, or null: a price far off the market, a size that got large, or a stop. */
export function moveNote(order: OpenOrder, change: OrderChange, { quote, available, leverage, settings }: MoveGuard): string | null {
  const price = change.price ?? movedPrice(order) ?? 0;
  const size = change.size ?? order.size;
  const isStop = isStopEntry(order);
  const notes: string[] = [];
  if (change.price !== undefined) {
    // a stop sits past the market on purpose: only its distance says anything
    const far = priceWarning({ side: order.side, price, market: isStop ? quote.last : quote.taker, maxCross: isStop ? Infinity : undefined });
    if (far) notes.push(far);
  }
  if (size > order.size) {
    const { pct } = needsReview({ kind: "perp", notional: size * price, leverage, reduceOnly: order.reduceOnly }, available, { ...settings, confirmOrders: false });
    if (pct !== undefined) notes.push(`Uses ${Math.round(pct)}% of your available balance`);
  }
  if (notes.length === 0 && isStop && settings.confirmActions) notes.push("This stop opens a position when it triggers");
  return notes.join(". ") || null;
}

export function guardFor(order: OpenOrder): MoveGuard {
  const account = useAccount.getState().desk?.venues.find((v) => v.venue === order.venue);
  return {
    quote: quoteFor(order),
    available: account?.availableUsd,
    leverage: heldLeverage(account?.positions.find((p) => p.kind === "perp" && p.symbol === order.symbol)),
    settings: useSettings.getState(),
  };
}

export function describeMove(order: OpenOrder, change: OrderChange, market: Sizing): string {
  const kind = isStopEntry(order) ? "stop" : "limit";
  const at = change.price === undefined ? "" : ` to ${formatNumber(change.price, stepDecimals(market.tick, market.decimals))}`;
  return `Move ${kind} ${order.side} ${sizeText(change.size ?? order.size, market)} ${order.symbol}${at}`;
}

/** Orders being moved: a second drag of the same line must not send a second replacement. */
const moving = new Set<string>();

/** Authorizes, swaps the orders and reports. False = the old order stands as it was, or may. */
export async function moveOrder(order: OpenOrder, change: OrderChange, market: Sizing, from: OrderFrom = "orders"): Promise<boolean> {
  const key = `${order.venue}:${order.venueOrderId}`;
  const reason = describeMove(order, change, market);
  if (moving.has(key)) {
    toast.info(`${reason}: this order is already being moved`);
    return false;
  }
  moving.add(key);
  try {
    if (!(await approved(reason))) return false;
    const request = replacementOrder(order, change, market);
    const { result, error } = await sendMove(order, request, from);
    const isGone = result?.status === "rejected" || result?.status === "cancelled";
    if (result && !isGone) {
      const at = formatNumber(result.avgPrice ?? change.price ?? movedPrice(order) ?? 0, stepDecimals(market.tick, market.decimals));
      const o = orderOutcome(result, reason.replace("Move ", ""), Number(request.size.value), at);
      toast[o.level](result.status === "open" ? reason.replace("Move ", "Moved ") : o.text, o.level === "error" ? { duration: Infinity } : undefined);
      if (result.filledSize > 0) playFill();
    } else if (error?.kind === "unknown") {
      toast.warning(`${reason}: the old order is gone and the new one isn't confirmed. Check open orders before you place it again.`, { duration: Infinity });
    } else {
      toast.error(`${reason}: the old order is gone and no new one was placed. ${error?.message ?? result?.message ?? "The venue refused it"}`, { duration: Infinity });
    }
    return true;
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
    else toast.error(`${reason} failed: ${err.message}. The old order wasn't changed.`, { duration: Infinity });
    return false;
  } finally {
    moving.delete(key);
  }
}
