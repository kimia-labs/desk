import { formatNumber } from "@/lib/format";
import { coinOf } from "@/lib/netExposure";
import { feeOf } from "@/lib/pairs";
import { DEFAULT_SLIPPAGE_BPS, decimal, findReducible, floorToStep, marginFor, stepDecimals, validateTpsl, type PerpSide, type TpslLeg } from "@/lib/trading";
import { VENUE_LABEL, isPerpVenue, type Book, type ErrorDto, type Level, type Market, type OrderAnswer, type Position, type Ticker, type VenueAccount } from "@/model";
import { STALE_AFTER_MS, type Feed } from "@/store/market";
import type { VenueGate } from "@/store/ui";
import { walkBook } from "@/widgets/order-ticket/preTrade/check";

// Compares one market order across venues and splits it when that is cheaper. Pure.
//
// Cost of a leg (USD) = slippage + taker fee + funding, where, with side = +1 long / -1 short:
//   slippage = side * (average fill - ref) * size, ref = mean mid of the venues that can trade
//   fee      = fill * size * the venue's taker fee
//   funding  = side * hourly rate * FUNDING_HOURS * fill * size (positive rate: longs pay)
// Closing is not priced in, and neither are Solana network fees on Phoenix.

export const FUNDING_HOURS = 8;
const BPS = 10_000;
/** Lot when the venue doesn't say. */
export const UNKNOWN_LOT = 0.000001;
/** A split may send at most this much less (lot rounding) than the single venue it is compared with. */
const MAX_ROUNDING = 0.01;
/** Mids further apart than this: likely two different assets under one ticker. */
const MAX_PRICE_GAP = 0.05;
/** A split adds an order that can fail, so it must save at least both of these. */
const MIN_SPLIT_SAVING = { usd: 0.1, bps: 0.5 };
const EPSILON = 1e-9;

export type RouteInput = { side: PerpSide; size: number; leverage: number; /** Leverage the trader picked, to set on the venue; missing = leave the account as it is. */ setLeverage?: number; reduceOnly: boolean; takeProfit?: TpslLeg; stopLoss?: TpslLeg; /** The market order's cap. */ slippageBps?: number };
/** Live state of one venue's market for the coin. */
export type VenueState = { market: Market; book?: Book; ticker?: Ticker; feed: Feed; account?: VenueAccount; gate?: VenueGate };
export type RouteLeg = { market: Market; size: number; fill: number; slippageUsd: number; feeUsd: number; fundingUsd: number; costUsd: number; marginUsd: number };
export type Route = { input: RouteInput; legs: RouteLeg[]; size: number; costUsd: number; bps: number };
export type VenueRow = { market: Market; route?: Route; reason?: string };
export type Comparison = {
  /** In the order given, so rows never move under the pointer. */
  rows: VenueRow[];
  best?: Route;
  /** Only when really cheaper than `best`, or when no single venue can take the order. */
  split?: Route & { savesUsd?: number };
};

const signOf = (side: PerpSide) => (side === "long" ? 1 : -1);
const sum = (ns: number[]) => ns.reduce((a, b) => a + b, 0);
const lotOf = (m: Market) => m.lot ?? UNKNOWN_LOT;
const midOf = (b: Book) => (b.bids[0].price + b.asks[0].price) / 2;
export const sizeText = (size: number, m: Market) => decimal(size, stepDecimals(m.lot, 6));

/** Every venue's perp for the same coin, `market` included. shortcut: venues quoting the coin in another unit (BONK, kBONK) are left out, convert sizes when that is asked for. */
export function peersOf(market: Market, markets: Market[]): Market[] {
  if (market.kind !== "perp") return [];
  const own = coinOf(market);
  return markets.filter((m) => {
    if (m.kind !== "perp" || !isPerpVenue(m.venue)) return false;
    const { coin, units } = coinOf(m);
    return coin === own.coin && units === own.units;
  });
}

const heldPosition = (v: VenueState, side: PerpSide): Position | undefined => {
  const positions = v.account?.positions ?? [];
  return positions[findReducible(positions, v.market, side)];
};

// abs: a venue clock ahead of ours must not make an old book look fresh forever
const isOld = (at: number, now: number) => Math.abs(now - at) > STALE_AFTER_MS;

/** Why the venue can't take any part of the order, whatever the size. */
function blockedReason(v: VenueState, input: RouteInput, now: number): string | null {
  const { market, book, ticker, feed, account, gate } = v;
  if (market.isolatedOnly) return "Isolated margin only";
  if (account?.status === "needs_key") return "Not linked";
  if (gate === "not_onboarded") return "Account not set up";
  if (gate === "beta_required") return "Needs a beta code";
  if (gate === "geo_blocked" && !input.reduceOnly) return "Not in your region";
  if (feed.status !== "live") return "Not connected";
  if (!account) return "Account not loaded";
  if (account.status !== "ok") return "Account out of date";
  if (!book) return "Waiting for prices";
  if (isOld(feed.updatedAt, now) || isOld(book.updatedAt, now)) return "Prices out of date";
  if (!book.bids.length || !book.asks.length) return "Book too thin";
  if (ticker?.fundingLong === undefined) return "No funding rate";
  if (!input.reduceOnly && market.maxLeverage !== undefined && (input.setLeverage ?? 0) > market.maxLeverage) return `Max ${market.maxLeverage}x`;
  if (input.reduceOnly && !heldPosition(v, input.side)) return "No position to reduce";
  return null;
}

/** Levels the order can take before the venue's own slippage cap stops it. */
function takeable(v: VenueState, { side, slippageBps = DEFAULT_SLIPPAGE_BPS }: RouteInput): Level[] {
  const { bids, asks } = v.book!;
  const refs = [midOf(v.book!), v.ticker?.mark ?? midOf(v.book!)];
  const cap = slippageBps / BPS;
  // venues cap from the mark, the mid or the touch: keep to the tightest of them
  if (side === "long") return asks.filter((l) => l.price <= Math.min(...refs) * (1 + cap));
  return bids.filter((l) => l.price >= Math.max(...refs) * (1 - cap));
}

/** The ticket's leverage, held to what this market allows. */
export const leverageOn = (market: Market, input: RouteInput) => Math.min(input.leverage, market.maxLeverage ?? Infinity);

/** Prices `size` on one venue, or says why it can't be sent there. The venue has passed `blockedReason`. */
function priceLeg(v: VenueState, input: RouteInput, size: number, ref: number): RouteLeg | string {
  const { market, account } = v;
  const held = input.reduceOnly ? heldPosition(v, input.side)!.size : undefined;
  if (held !== undefined && size > held * (1 + EPSILON)) return `Only ${sizeText(held, market)} to reduce`;
  const sent = floorToStep(size, lotOf(market));
  const minSize = Math.max(market.lot ?? 0, market.minSize ?? 0);
  if (sent <= 0 || sent < minSize) return `Minimum ${minSize || UNKNOWN_LOT} ${market.symbol}`;
  const fill = walkBook(takeable(v, input), sent);
  if (fill === undefined) return "Book too thin";
  const usd = fill * sent;
  const isWholeClose = held !== undefined && sent >= held * (1 - EPSILON);
  const minUsd = market.minNotionalUsd ?? 0;
  if (!isWholeClose && Math.min(fill, v.ticker?.mark ?? fill) * sent < minUsd) return `Minimum $${minUsd}`;
  const side = signOf(input.side);
  const feeUsd = usd * feeOf(market);
  const marginUsd = input.reduceOnly ? 0 : marginFor(usd, leverageOn(market, input));
  if (!input.reduceOnly) {
    if (account?.availableUsd === undefined) return "Balance unknown";
    if (marginUsd + feeUsd > account.availableUsd) return "Not enough margin";
    const { takeProfit, stopLoss } = validateTpsl({ entry: fill, side: input.side, takeProfit: input.takeProfit, stopLoss: input.stopLoss });
    if (takeProfit ?? stopLoss) return (takeProfit ?? stopLoss)!;
  }
  const slippageUsd = side * (fill - ref) * sent;
  const fundingUsd = side * v.ticker!.fundingLong! * FUNDING_HOURS * usd;
  return { market, size: sent, fill, slippageUsd, feeUsd, fundingUsd, costUsd: slippageUsd + feeUsd + fundingUsd, marginUsd };
}

function routeOf(input: RouteInput, legs: RouteLeg[], ref: number): Route {
  const size = sum(legs.map((l) => l.size));
  const costUsd = sum(legs.map((l) => l.costUsd));
  return { input, legs, size, costUsd, bps: (costUsd / (ref * size)) * BPS };
}

/** Sizes per venue, taking the cheapest level (price, fee and funding) across all books first, within each venue's margin or position. */
function shareOut(venues: VenueState[], input: RouteInput): number[] {
  const side = signOf(input.side);
  const levels = venues.flatMap((v, i) => {
    const perUsd = feeOf(v.market) + side * v.ticker!.fundingLong! * FUNDING_HOURS;
    return takeable(v, input).map((l) => ({ i, price: l.price, size: l.size, unitCost: l.price * (side + perUsd) }));
  });
  levels.sort((a, b) => a.unitCost - b.unitCost);
  const room = venues.map((v) =>
    input.reduceOnly ? { usd: Infinity, size: heldPosition(v, input.side)!.size } : { usd: (v.account?.availableUsd ?? 0) / (1 / leverageOn(v.market, input) + feeOf(v.market)), size: Infinity },
  );
  const sizes = venues.map(() => 0);
  let left = input.size;
  for (const l of levels) {
    if (left <= 0) break;
    const take = Math.min(left, l.size, room[l.i].size, room[l.i].usd / l.price);
    sizes[l.i] += take;
    room[l.i].size -= take;
    room[l.i].usd -= take * l.price;
    left -= take;
  }
  return sizes;
}

/** Shares floored to each venue's lot, with what that drops put back on whichever leg can take most of it. Never above the size asked for. */
function splitOver(venues: VenueState[], input: RouteInput, ref: number): Route | undefined {
  const shares = shareOut(venues, input);
  if (sum(shares) < input.size * (1 - EPSILON)) return undefined;
  const floored = shares.map((s, i) => floorToStep(s, lotOf(venues[i].market)));
  const dropped = Math.max(0, sum(shares) - sum(floored));
  const routes = venues.flatMap((v, extra) => {
    const sizes = floored.map((s, i) => (i === extra ? floorToStep(s + dropped, lotOf(v.market)) : s));
    if (sizes.some((s) => s <= 0)) return [];
    const legs = venues.map((venue, i) => priceLeg(venue, input, sizes[i], ref));
    return legs.every((l) => typeof l !== "string") ? [routeOf(input, legs, ref)] : [];
  });
  const largest = Math.max(...routes.map((r) => r.size));
  return cheapest(routes.filter((r) => r.size >= largest * (1 - EPSILON)));
}

/** Every combination of two or more venues, so one whose share is below its minimum drops out. */
function groupsOf(venues: VenueState[]): VenueState[][] {
  const all = venues.reduce<VenueState[][]>((groups, v) => [...groups, ...groups.map((g) => [...g, v])], [[]]);
  return all.filter((g) => g.length > 1);
}

const cheapest = (routes: Route[]) => routes.reduce<Route | undefined>((a, b) => (a && a.bps <= b.bps ? a : b), undefined);

/** Per unit, as lot rounding can leave the two a fraction of a lot apart. */
const savingUsd = (from: Route, to: Route, ref: number) => ((from.bps - to.bps) / BPS) * ref * to.size;
const isWorthSplitting = (from: Route, to: Route, ref: number) => to.size >= from.size * (1 - MAX_ROUNDING) && from.bps - to.bps >= MIN_SPLIT_SAVING.bps && savingUsd(from, to, ref) >= MIN_SPLIT_SAVING.usd;

/** `home` is the ticket's own market: a venue priced far from it is treated as another asset. */
export function compareVenues(venues: VenueState[], home: Market, input: RouteInput, now: number): Comparison {
  if (!(input.size > 0)) return { rows: [] };
  const reasons = venues.map((v) => blockedReason(v, input, now));
  const live = venues.filter((_, i) => reasons[i] === null);
  const anchor = live.find((v) => v.market.id === home.id) ?? live[0];
  const isSameAsset = (v: VenueState) => Math.abs(midOf(v.book!) / midOf(anchor.book!) - 1) <= MAX_PRICE_GAP;
  const usable = live.filter(isSameAsset);
  const ref = sum(usable.map((v) => midOf(v.book!))) / usable.length;

  const rows = venues.map((v, i): VenueRow => {
    const { market } = v;
    if (reasons[i] !== null) return { market, reason: reasons[i] };
    if (!usable.includes(v)) return { market, reason: "Price over 5% away" };
    const leg = priceLeg(v, input, input.size, ref);
    return typeof leg === "string" ? { market, reason: leg } : { market, route: routeOf(input, [leg], ref) };
  });
  const best = cheapest(rows.flatMap((r) => r.route ?? []));
  // every extra order has to pay for itself, so two legs win over three that save a fraction more
  const groups = groupsOf(usable);
  let pick = best;
  for (let n = 2; n <= usable.length; n++) {
    const next = cheapest(groups.filter((g) => g.length === n).flatMap((g) => splitOver(g, input, ref) ?? []));
    if (next && (!pick || isWorthSplitting(pick, next, ref))) pick = next;
  }
  if (!pick || pick === best) return { rows, best };
  return { rows, best, split: { ...pick, savesUsd: best && savingUsd(best, pick, ref) } };
}

/** Last look before sending: why this leg must not go out now, or null. */
export function recheckLeg(leg: RouteLeg, input: RouteInput, venue: VenueState | undefined, now: number): string | null {
  if (!venue) return "Market not found";
  const blocked = blockedReason(venue, input, now);
  if (blocked) return blocked;
  const fresh = priceLeg(venue, input, leg.size, leg.fill);
  if (typeof fresh === "string") return fresh;
  const worseBps = ((signOf(input.side) * (fresh.fill - leg.fill)) / leg.fill) * BPS;
  return worseBps > (input.slippageBps ?? DEFAULT_SLIPPAGE_BPS) ? `Price moved ${formatNumber(worseBps / 100, 2)}% against you` : null;
}

/** "Phoenix", or "3.2 on Phoenix + 1.8 on Pacifica" */
export function routeText({ legs }: Route): string {
  if (legs.length === 1) return VENUE_LABEL[legs[0].market.venue];
  return legs.map((l) => `${sizeText(l.size, l.market)} on ${VENUE_LABEL[l.market.venue]}`).join(" + ");
}

/** What became of one leg of a split. */
export type LegOutcome = { leg: RouteLeg } & ({ answer: OrderAnswer } | { error: ErrorDto } | { notSent: string });
/** The venue never confirmed: it may have landed, so it is checked and never sent again. */
export const isUnconfirmed = (o: LegOutcome) => "error" in o && o.error.kind === "unknown";

function legText(o: LegOutcome): string {
  const venue = VENUE_LABEL[o.leg.market.venue];
  const size = sizeText(o.leg.size, o.leg.market);
  if ("notSent" in o) return `${venue}: not sent (${o.notSent})`;
  if ("error" in o) return `${venue}: ${size} ${isUnconfirmed(o) ? "not confirmed" : `failed (${o.error.message})`}`;
  const { status, filledSize, avgPrice, message } = o.answer;
  const at = avgPrice === null ? "" : ` @ $${formatNumber(avgPrice, o.leg.market.decimals)}`;
  const note = message ? ` (${message})` : "";
  if (status === "filled") return `${venue}: filled ${decimal(filledSize, 6)}${at}${note}`;
  if (filledSize > 0) return `${venue}: filled ${decimal(filledSize, 6)} of ${size}${at}${note}`;
  return `${venue}: ${size} ${status}${note}`;
}

/** One toast for the whole split: the total filled, then every leg. */
export function splitReport(describe: string, outcomes: LegOutcome[]): { isDone: boolean; text: string } {
  const filled = sum(outcomes.map((o) => ("answer" in o ? o.answer.filledSize : 0)));
  const asked = sum(outcomes.map((o) => o.leg.size));
  const isDone = outcomes.every((o) => "answer" in o && o.answer.status === "filled" && !o.answer.message);
  const parts = [`${isDone ? "Filled" : `Filled ${decimal(filled, 6)} of ${decimal(asked, 6)}`} · ${describe}`, ...outcomes.map(legText)];
  if (outcomes.some(isUnconfirmed)) parts.push("Check the unconfirmed order in the ticket before placing more");
  else if (!isDone) parts.push("Nothing is sent again on its own");
  return { isDone, text: `${parts.join(". ")}.` };
}
