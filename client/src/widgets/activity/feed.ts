import type { Desk, Fill, OpenOrder, OrderSide, Venue } from "@/model";

// Activity feed: fills + order events, newest first. The desk only shows what rests now, so
// "closed" (filled or cancelled) comes from diffing successive desks while the widget is open.

export type ActivityKind = "trade" | "placed" | "closed";
export type ActivityFilter = "all" | "trades" | "orders";
export type VenueFilter = Venue | "all";

export type ActivityEvent = {
  id: string;
  at: number;
  venue: Venue;
  symbol: string;
  kind: ActivityKind;
  side: OrderSide;
  size: number;
  price?: number;
  pnlUsd?: number;
};

export const MAX_ROWS = 200;

const orderKey = (o: OpenOrder) => `${o.venue}:${o.venueOrderId}`;

export function fillEvents(fills: Fill[]): ActivityEvent[] {
  return fills.map((f) => ({
    id: `fill:${f.venue}:${f.id}`,
    at: f.at,
    venue: f.venue,
    symbol: f.symbol,
    kind: "trade",
    side: f.side,
    size: f.size,
    price: f.price,
    pnlUsd: f.pnlUsd,
  }));
}

function orderEvent(o: OpenOrder, kind: Exclude<ActivityKind, "trade">, at: number): ActivityEvent {
  return { id: `${kind}:${orderKey(o)}`, at, venue: o.venue, symbol: o.symbol, kind, side: o.side, size: o.size, price: o.price ?? o.triggerPrice };
}

/** Resting orders that carry a creation time. */
export function placedEvents(orders: OpenOrder[]): ActivityEvent[] {
  return orders.flatMap((o) => (o.createdAt === undefined ? [] : [orderEvent(o, "placed", o.createdAt)]));
}

const restingOrders = (desk: Desk) => desk.venues.flatMap((v) => v.openOrders);

/** Orders gone from `next` since `prev`. Venues not "ok" in `next` are skipped (an empty list there means no data). */
export function closedOrderEvents(prev: Desk, next: Desk, at: number): ActivityEvent[] {
  const liveVenues = new Set(next.venues.filter((v) => v.status === "ok").map((v) => v.venue));
  const stillResting = new Set(restingOrders(next).map(orderKey));
  return restingOrders(prev)
    .filter((o) => liveVenues.has(o.venue) && !stillResting.has(orderKey(o)))
    .map((o) => orderEvent(o, "closed", at));
}

const KIND_FILTER: Record<ActivityFilter, (e: ActivityEvent) => boolean> = {
  all: () => true,
  trades: (e) => e.kind === "trade",
  orders: (e) => e.kind !== "trade",
};

/** Filtered, newest first, capped at MAX_ROWS. */
export function buildFeed(events: ActivityEvent[], filter: ActivityFilter, venue: VenueFilter): ActivityEvent[] {
  return events
    .filter((e) => KIND_FILTER[filter](e) && (venue === "all" || e.venue === venue))
    .sort((a, b) => b.at - a.at)
    .slice(0, MAX_ROWS);
}
