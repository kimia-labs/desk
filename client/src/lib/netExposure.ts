import { formatNumber } from "@/lib/format";
import type { PairState } from "@/gen";
import { PAIR_ALIASES, isHeld } from "@/lib/pairs";
import { reduceOrder } from "@/lib/tradeActions";
import { findReducible } from "@/lib/trading";
import { VENUE_LABEL, type Market, type OrderRequest, type Position, type Ticker, type VenueAccount } from "@/model";

// Net perp exposure per coin across venues, and the reduce-only orders that flatten it. Pure.

/** Float slack, relative to the coin's gross size, under which a net counts as flat. */
const FLAT_EPSILON = 1e-9;
/** Same symbol but marks further apart than this: likely two different assets (SPX6900 vs S&P 500). */
const MAX_PRICE_GAP = 0.05;

/** One name per coin, and how many coins one unit of the venue's symbol is (kBONK = 1000 BONK). */
export function coinOf({ venue, symbol }: Pick<Position, "venue" | "symbol">): { coin: string; units: number } {
  const thousands = /^(?:k|1000)(?=[A-Z])/.exec(symbol);
  if (thousands) return { coin: symbol.slice(thousands[0].length), units: 1000 };
  const alias = venue === "phoenix" ? PAIR_ALIASES.find(([, phoenix]) => phoenix === symbol) : undefined;
  return { coin: alias?.[0] ?? symbol, units: 1 };
}

/** `size` in coins (not venue units), always positive. */
export type NetLeg = { position: Position; size: number; units: number };
export type Net = {
  coin: string;
  /** Coins; positive = net long, exactly 0 when flat. */
  size: number;
  /** Size-weighted mark per coin; undefined while any leg's mark is unknown. */
  price?: number;
  /** Largest first. */
  legs: NetLeg[];
};

const signOf = (p: Position) => (p.side === "short" ? -1 : 1);
const sum = (ns: number[]) => ns.reduce((a, b) => a + b, 0);
const snapFlat = (net: number, gross: number) => (Math.abs(net) <= gross * FLAT_EPSILON ? 0 : net);

export function netExposures(positions: Position[]): Net[] {
  const byCoin = new Map<string, NetLeg[]>();
  for (const position of positions) {
    if (position.kind !== "perp") continue;
    const { coin, units } = coinOf(position);
    byCoin.set(coin, [...(byCoin.get(coin) ?? []), { position, units, size: position.size * units }]);
  }
  return [...byCoin].map(([coin, legs]) => {
    const gross = sum(legs.map((l) => l.size));
    const isPriced = gross > 0 && legs.every((l) => l.position.mark > 0);
    return {
      coin,
      size: snapFlat(sum(legs.map((l) => signOf(l.position) * l.size)), gross),
      price: isPriced ? sum(legs.map((l) => l.position.size * l.position.mark)) / gross : undefined,
      legs: legs.sort((a, b) => b.size - a.size),
    };
  });
}

/** Net size once `delta` coins (signed) are added. */
export const netAfter = (net: Net, delta: number) => snapFlat(net.size + delta, sum(net.legs.map((l) => l.size)) + Math.abs(delta));

/** What a reduce-only order of `delta` (signed, venue units) can do: at most close this venue's opposite position. */
export function reduceOnlyDelta(positions: Position[], market: Market, delta: number) {
  const held = positions[findReducible(positions, market, delta > 0 ? "long" : "short")]?.size ?? 0;
  return Math.sign(delta) * Math.min(Math.abs(delta), held);
}

/** "long 4.00" / "flat" */
export function netText(size: number) {
  if (size === 0) return "flat";
  const abs = Math.abs(size);
  return `${size > 0 ? "long" : "short"} ${formatNumber(abs, abs < 1 ? 4 : 2)}`;
}

export type FlattenOrder = { position: Position; order: OrderRequest };
/** `left`: coins still net after the orders (lot rounding, venue minimums). */
export type FlattenPlan = { orders: FlattenOrder[]; left: number } | { blocked: string };

const isOutOfDate = (v: VenueAccount) => v.venue !== "jupiter_predict" && (v.status === "stale" || v.status === "disconnected");

/** A perp leg of this pair is in the coin. A spot long is keyed by mint, so only its perp short can match. */
const isPairOn = (coin: string, pair: PairState) => [pair.long, pair.short].some((l) => l.venue !== "solana" && coinOf(l).coin === coin);

/** Reduce-only market closes on the larger side, biggest leg first, or why none can be sent. `pairs`: null = not loaded. */
export function flattenPlan(
  net: Net,
  venues: VenueAccount[],
  pairs: PairState[] | null,
  lookup: (p: Position) => { market?: Market; ticker?: Ticker },
): FlattenPlan {
  if (!pairs) return { blocked: "Checking open pairs" };
  // reducing one leg would leave the pair's other leg unhedged
  if (pairs.some((p) => isHeld(p) && isPairOn(net.coin, p))) return { blocked: "Part of an open pair" };
  // a venue that is behind may hide a leg, so the net itself can't be trusted
  const behind = venues.find(isOutOfDate);
  if (behind) return { blocked: `${VENUE_LABEL[behind.venue]} not up to date` };
  const legs = net.legs.map((l) => ({ ...l, ...lookup(l.position) }));
  // the ticker counts too: Pacifica reports the entry as mark until it has a price
  const isLoaded = legs.every((l) => l.market && (l.ticker?.mark ?? l.ticker?.last ?? 0) > 0);
  if (net.price === undefined || !isLoaded) return { blocked: "Waiting for prices" };
  const prices = legs.map((l) => l.position.mark / l.units);
  if (Math.max(...prices) > Math.min(...prices) * (1 + MAX_PRICE_GAP)) return { blocked: "Venue prices differ over 5%" };

  const orders: FlattenOrder[] = [];
  let left = Math.abs(net.size);
  for (const { position, units, size: legSize, market } of legs) {
    if (left === 0) break;
    if (signOf(position) !== Math.sign(net.size)) continue;
    const isWhole = left >= legSize;
    const order = reduceOrder(position, isWhole ? position.size : left / units, market);
    if (!order) continue;
    const size = Number(order.size.value);
    const isBelowMin = size < (market?.minSize ?? 0) || (!isWhole && size * position.mark < (market?.minNotionalUsd ?? 0));
    if (isBelowMin) continue;
    orders.push({ position, order });
    left = snapFlat(left - size * units, legSize);
  }
  return orders.length > 0 ? { orders, left } : { blocked: "Below the minimum order" };
}

/** Orders already sent for a coin. `until`: Infinity while in flight, then when to stop waiting for positions. */
export type Sent = { legs: Position[]; until: number };

/** True until every reduced position has moved: a second flatten on the old sizes would overshoot. */
export function isSettling(sent: Sent | undefined, positions: Position[], now: number) {
  if (!sent || now >= sent.until) return false;
  if (sent.until === Infinity) return true;
  return sent.legs.some((l) => positions.some((p) => p.venue === l.venue && p.symbol === l.symbol && p.side === l.side && p.size === l.size));
}
