import type { OrderFrom } from "@/gen";
import { toast } from "sonner";
import { cancelOrder, isCancellable, setTpsl } from "@/lib/tradeActions";
import { decimal, stepDecimals } from "@/lib/trading";
import { VENUE_LABEL, type Desk, type Market, type OpenOrder, type Position } from "@/model";
import { useAccount } from "@/store/account";
import { marketById, useMarket } from "@/store/market";

// One-key actions shared by the trading hotkeys and the CLI: cancel the last order, breakeven stop.

const keyOf = (o: OpenOrder) => `${o.venue}:${o.venueOrderId}`;

/** When each open order first showed, for venues that give no time. 0 = it was there when the venue was first read. */
export type FirstSeen = { venues: ReadonlySet<string>; orders: ReadonlyMap<string, number> };
const NOTHING: FirstSeen = { venues: new Set(), orders: new Map() };

export function noteSeen(seen: FirstSeen, desk: Desk | null, now: number): FirstSeen {
  if (!desk) return NOTHING;
  const venues = new Set(seen.venues);
  const orders = new Map<string, number>();
  for (const v of desk.venues) {
    const isKnown = seen.venues.has(v.venue);
    if (v.status === "ok") venues.add(v.venue);
    for (const o of v.openOrders) orders.set(keyOf(o), seen.orders.get(keyOf(o)) ?? (isKnown ? now : 0));
  }
  return { venues, orders };
}

let seen = noteSeen(NOTHING, useAccount.getState().desk, 0);
useAccount.subscribe((s, prev) => {
  if (s.desk !== prev.desk) seen = noteSeen(seen, s.desk, Date.now());
});

/** The newest of `orders`; null when there is none, "unclear" when their order isn't known. */
export function newestOrder(orders: OpenOrder[], first: FirstSeen): OpenOrder | "unclear" | null {
  const at = (o: OpenOrder) => o.createdAt ?? first.orders.get(keyOf(o)) ?? 0;
  const [newest, next] = [...orders].sort((a, b) => at(b) - at(a));
  if (!newest) return null;
  return next && at(next) === at(newest) ? "unclear" : newest;
}

/** Cancels the newest of `orders` (TP / SL stay). Says why when there is nothing to cancel. */
export async function cancelLastOrder(orders: OpenOrder[], symbol: string, from: OrderFrom): Promise<string | null> {
  const last = newestOrder(orders.filter(isCancellable), seen);
  if (!last) return `No open ${symbol} orders`;
  if (last === "unclear") return `Can't tell which ${symbol} order is the last one. Cancel it from Orders`;
  const reason = `Cancel ${last.side} ${last.size} ${last.symbol}${last.price === undefined ? "" : ` @ ${last.price}`} on ${VENUE_LABEL[last.venue]}`;
  if (await cancelOrder(last, reason, from)) toast.success(reason.replace("Cancel", "Cancelled"));
  return null;
}

type Pricing = Pick<Market, "tick" | "decimals">;

/**
 * Stop at the entry price, on the tick that is not worse than it. An error when it would trigger at once, or
 * loosen a stop that is already better. shortcut: fees are not counted, add them when a venue sends its close fee.
 */
export function breakevenStop(p: Position, mark: number, market: Pricing): { trigger: string } | { error: string } {
  if (p.kind !== "perp") return { error: "Only a perp position can have a stop" };
  const isLong = p.side === "long";
  const steps = p.entry / market.tick;
  const isOnTick = Math.abs(steps - Math.round(steps)) < 1e-6;
  const trigger = (isOnTick ? Math.round(steps) : isLong ? Math.ceil(steps) : Math.floor(steps)) * market.tick;
  if (!(trigger > 0) || !(mark > 0)) return { error: "No price to set the stop against" };
  if (isLong ? mark <= trigger : mark >= trigger) return { error: "The position isn't in profit, so a stop at entry would trigger at once" };
  if (p.stopLoss !== undefined && (isLong ? p.stopLoss >= trigger : p.stopLoss <= trigger)) return { error: "The stop is already at entry or better" };
  return { trigger: decimal(trigger, stepDecimals(market.tick, market.decimals)) };
}

/** Moves the stop-loss to entry. Resolves to why it can't, or null once it was sent. */
export async function setBreakevenStop(position: Position, from: OrderFrom): Promise<string | null> {
  const id = `${position.venue}:${position.symbol}`;
  const market = marketById(id);
  if (!market) return "Market not found";
  const stop = breakevenStop(position, useMarket.getState().tickers[id]?.mark ?? position.mark, market);
  if ("error" in stop) return stop.error;
  await setTpsl(position, { stopLoss: { triggerPrice: stop.trigger, limitPrice: null } }, from);
  return null;
}
