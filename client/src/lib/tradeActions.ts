import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import type { OrderFrom } from "@/gen";
import { formatCents, formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { asksPasswordPerSend, authorize } from "@/lib/touchId";
import { decimal, orderOutcome, panicSlippage, stepDecimals } from "@/lib/trading";
import {
  VENUE_LABEL,
  type ErrorDto,
  type Market,
  type OrderAnswer,
  type OpenOrder,
  type OrderRequest,
  type OrderResult,
  type Position,
  type TpSl,
  type Venue,
} from "@/model";
import { useAccount } from "@/store/account";
import { record, sendOrder } from "@/store/journal";
import { marketById } from "@/store/market";
import { marketSlippageBps, useSettings } from "@/store/settings";

// Position and order actions shared by Positions, the navbar panic menu, hotkeys and the chart.
// Builders are pure; runners authorize once, send, and report through toasts. An unconfirmed
// ("unknown") order is never retried: the user checks it via orderStatus.

/** Lot, tick and decimals of the position's market; tests pass their own. */
type Sizing = Pick<Market, "lot" | "tick" | "decimals">;

const SIZE_DECIMALS_WITHOUT_LOT = 6;
/** Float slack so 0.3 / 0.1 still counts as 3 lots. */
const LOT_EPSILON = 1e-9;
const UNSUPPORTED = "unsupported";

const marketOf = (p: Position) => marketById(`${p.venue}:${p.symbol}`);
const marketName = (p: Position) => marketOf(p)?.name ?? p.symbol;
const closeVerb = (p: Position) => (p.kind === "prediction" ? "Sell" : "Close");
const sizeOf = (order: OrderRequest) => Number(order.size.value);
const isFill = (r: OrderResult) => r.status === "filled" || r.status === "partially_filled";
/** "sell 4 SOL-PERP on Pacifica" */
export const orderText = (p: Position, order: OrderRequest) => `${order.side} ${order.size.value} ${marketName(p)} on ${VENUE_LABEL[p.venue]}`;
export const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

export type TpslLeg = "takeProfit" | "stopLoss";
export const TPSL_LABEL: Record<TpslLeg, string> = { takeProfit: "TP", stopLoss: "SL" };

/** Trigger row of a position's TP / SL in openOrders, else null. A stop that isn't reduce-only opens a position: no leg. */
export function tpslLegOf(order: OpenOrder): TpslLeg | null {
  if (order.triggerPrice === undefined || !order.reduceOnly) return null;
  if (order.orderType.startsWith("take_profit")) return "takeProfit";
  if (order.orderType.startsWith("stop")) return "stopLoss";
  return null;
}

/** "TP" / "SL" for an exit, "Stop" for a trigger order that opens a position, null without a trigger. */
export function triggerLabel(order: OpenOrder): string | null {
  const leg = tpslLegOf(order);
  if (leg) return TPSL_LABEL[leg];
  return order.triggerPrice === undefined ? null : "Stop";
}

/** Rows closing this position. More than one when several entries each brought their own exit. */
export function findTpslRows(orders: OpenOrder[], position: Position, leg: TpslLeg): OpenOrder[] {
  const { side } = closingSide(position);
  return orders.filter((o) => o.venue === position.venue && o.symbol === position.symbol && o.side === side && tpslLegOf(o) === leg);
}

/** What cancel-all removes: TP/SL legs stay (they guard positions); pending Jupiter orders can't be cancelled. */
export const isCancellable = (order: OpenOrder) => order.status !== "pending" && tpslLegOf(order) === null;

/** Floors to a whole number of lots (never rounds up: a reduce must not exceed the position). */
function floorToLot(size: number, lot: number | undefined): string {
  const decimals = stepDecimals(lot, SIZE_DECIMALS_WITHOUT_LOT);
  const step = lot ?? 10 ** -decimals;
  return decimal(Math.floor(size / step + LOT_EPSILON) * step, decimals);
}

/** Opposite side of the position: reduce-only for perps, sell the held outcome for predictions. */
function closingSide(p: Position): Pick<OrderRequest, "side" | "outcome" | "reduceOnly"> {
  const isPrediction = p.kind === "prediction";
  return {
    side: isPrediction || p.side === "long" ? "sell" : "buy",
    outcome: isPrediction ? p.side : undefined,
    reduceOnly: !isPrediction,
  };
}

// ---- builders ----

/**
 * Market order closing `fraction` (0 < f ≤ 1) of the position, floored to the lot.
 * null when that floors to zero.
 */
export function closeOrder(position: Position, fraction = 1, market: Sizing | undefined = marketOf(position)): OrderRequest | null {
  if (!(fraction > 0 && fraction <= 1)) throw new RangeError(`close fraction ${fraction} not in (0, 1]`);
  return reduceOrder(position, position.size * fraction, market);
}

/** Market order closing `amount` (venue units) of the position, floored to the lot; null when that floors to zero. */
export function reduceOrder(position: Position, amount: number, market: Sizing | undefined, slippageBps = marketSlippageBps()): OrderRequest | null {
  const size = floorToLot(amount, market?.lot);
  if (Number(size) === 0) return null;
  return {
    clientId: crypto.randomUUID(),
    symbol: position.symbol,
    ...closingSide(position),
    kind: { type: "market", slippageBps },
    size: { unit: "base", value: size },
  };
}

/**
 * Reduce-only GTC limit for the whole perp position at `bestPrice` (caller picks the book side).
 * null for predictions or a size below one lot.
 */
export function limitAtBestOrder(position: Position, bestPrice: number, market: Sizing | undefined = marketOf(position)): OrderRequest | null {
  return limitExitOrder(position, bestPrice, 1, market);
}

/** Reduce-only GTC limit closing `fraction` of a perp; null for predictions or below one lot. */
export function limitExitOrder(position: Position, at: number, fraction: number, market: Sizing | undefined = marketOf(position)): OrderRequest | null {
  const close = position.kind === "perp" ? closeOrder(position, fraction, market) : null;
  if (!close) return null;
  const price = decimal(at, stepDecimals(market?.tick, market?.decimals ?? 2));
  return { ...close, kind: { type: "limit", price, tif: "gtc" } };
}

/**
 * Perps: [close the whole position, open the other side at the same size]. Sent one after the
 * other; the open goes out only once the close filled. null for predictions or below one lot.
 */
export function reverseOrders(position: Position, market: Sizing | undefined = marketOf(position)): [OrderRequest, OrderRequest] | null {
  const close = position.kind === "perp" ? closeOrder(position, 1, market) : null;
  if (!close) return null;
  return [close, { ...close, clientId: crypto.randomUUID(), reduceOnly: false }];
}

// ---- reporting ----

export function reportClose(position: Position, reason: string, result: OrderAnswer, requested = position.size) {
  const price = result.avgPrice ?? position.mark;
  const at = position.kind === "prediction" ? formatCents(price) : formatNumber(price, marketOf(position)?.decimals ?? 2);
  const o = orderOutcome(result, reason, requested, at);
  toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
  if (isFill(result)) playFill();
}

const keyOf = (p: Position) => `${p.venue}:${p.symbol}:${p.side}`;
/** Positions with a close the venue never confirmed. */
const unconfirmed = new Set<string>();

/** Whether a close or reverse asks first: the setting, and always after one that wasn't confirmed. */
export const asksFirst = (p: Position) => useSettings.getState().confirmActions || unconfirmed.has(keyOf(p));

/** Venue never confirmed: close may have landed. Sticky until user asks orderStatus; never auto-retried. */
export function checkClose(position: Position, reason: string, clientId: string, requested = position.size) {
  unconfirmed.add(keyOf(position));
  toast.warning(`${reason}: not confirmed. Check before closing again.`, {
    duration: Infinity,
    action: {
      label: "Check",
      onClick: async () => {
        try {
          const result = await source.orderStatus(position.venue, clientId);
          unconfirmed.delete(keyOf(position));
          if (result === null) toast.error(`${reason} didn't go through. Nothing was filled.`);
          else {
            record(result);
            reportClose(position, reason, result, requested);
          }
        } catch (e) {
          const err = toErrorDto(e);
          if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
          checkClose(position, reason, clientId, requested);
        }
      },
    },
  });
}

function reportFailure(position: Position, reason: string, order: OrderRequest, err: ErrorDto) {
  if (err.kind === "unknown") checkClose(position, reason, order.clientId, sizeOf(order));
  else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
}

/** Panic's close of what is left: a wider cap than a normal close, so a fast market still fills it. */
const panicClose = (position: Position, amount: number) => reduceOrder(position, amount, marketOf(position), panicSlippage(marketSlippageBps()));

// ---- runners ----

export async function approved(reason: string, orders?: [Venue, OrderRequest][]) {
  if (await authorize(reason, { orders })) return true;
  toast.info(`${reason}: cancelled`);
  return false;
}

/** Places the order; failures are reported here and resolve to null. */
async function send(position: Position, reason: string, order: OrderRequest, from: OrderFrom): Promise<OrderResult | null> {
  try {
    return await sendOrder(position.venue, order, from);
  } catch (e) {
    reportFailure(position, reason, order, toErrorDto(e));
    return null;
  }
}

async function sendAndReport(position: Position, reason: string, order: OrderRequest, from: OrderFrom) {
  const result = await send(position, reason, order, from);
  if (result) reportClose(position, reason, result, sizeOf(order));
  return result;
}

/** Positions being closed or reversed: a second press must not send a second order. */
const inFlight = new Set<string>();

async function oneAtATime(position: Position, reason: string, run: () => Promise<unknown>): Promise<void> {
  const key = keyOf(position);
  if (inFlight.has(key)) return void toast.info(`${reason}: an order for this position is still in flight`);
  inFlight.add(key);
  try {
    await run();
  } finally {
    inFlight.delete(key);
  }
}

async function authorizeAndSend(position: Position, reason: string, order: OrderRequest | null, from: OrderFrom) {
  if (!order) return void toast.error(`${reason}: size is below one lot`);
  await oneAtATime(position, reason, async () => {
    if (await approved(reason)) await sendAndReport(position, reason, order, from);
  });
}

export async function closePosition(position: Position, fraction = 1, from: OrderFrom = "positions"): Promise<void> {
  const share = fraction < 1 ? ` ${Math.round(fraction * 100)}%` : "";
  const reason = `${closeVerb(position)}${share} ${marketName(position)} ${position.side}`;
  await authorizeAndSend(position, reason, closeOrder(position, fraction), from);
}

export async function placeLimitAtBest(position: Position, bestPrice: number, from: OrderFrom = "positions"): Promise<void> {
  await authorizeAndSend(position, `Limit close ${marketName(position)} ${position.side}`, limitAtBestOrder(position, bestPrice), from);
}

/** Never opens the other side unless the close fully filled. */
export async function reversePosition(position: Position, from: OrderFrom = "positions"): Promise<void> {
  const name = marketName(position);
  const reason = `Reverse ${name} ${position.side}`;
  const orders = reverseOrders(position);
  if (!orders) return void toast.error(`${reason}: not possible for this position`);
  await oneAtATime(position, reason, async () => {
    if (!(await approved(reason, orders.map((o) => [position.venue, o])))) return;
    const [close, open] = orders;
    const closed = await sendAndReport(position, `Close ${name} ${position.side}`, close, from);
    if (closed?.status !== "filled") return;
    await sendAndReport(position, `Open ${name} ${position.side === "long" ? "short" : "long"}`, open, from);
  });
}

/** Sends a confirmed flatten plan (reduce-only, at most one order per position). false = not approved, nothing sent. */
export async function flattenNet(coin: string, orders: { position: Position; order: OrderRequest }[]): Promise<boolean> {
  if (!(await approved(`Flatten ${coin} net`, orders.map(({ position, order }) => [position.venue, order])))) return false;
  await Promise.all(orders.map(({ position, order }) => sendAndReport(position, `Flatten ${coin}: ${orderText(position, order)}`, order, "positions")));
  return true;
}

const CLOSE_TRIES = 3;
const STATUS_CHECKS = 5;
const RETRY_MS = 500;
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
/** Nothing landed and another try may work. "unknown" is never here: it may have landed. */
const RETRYABLE: ErrorDto["kind"][] = ["rejected", "rate_limited", "network", "timeout"];

/** Sends and, while the venue only accepted it, asks what became of it. Throws "unknown" when that stays open; null = never landed. */
async function sendSettled(venue: Venue, order: OrderRequest, from: OrderFrom): Promise<OrderAnswer | null> {
  let result: OrderAnswer | null = await sendOrder(venue, order, from);
  for (let i = 0; i < STATUS_CHECKS && (result?.status === "pending" || result?.status === "open"); i++) {
    await wait(RETRY_MS);
    result = await source.orderStatus(venue, order.clientId);
    if (result) record(result);
  }
  if (result?.status === "pending" || result?.status === "open") throw { kind: "unknown", message: "not confirmed" } satisfies ErrorDto;
  return result;
}

/**
 * Closes one position whole. A part fill or a refusal is tried again for what is left, at most
 * CLOSE_TRIES times: never more than the venue still shows, nor than our own fills leave (its
 * account may lag). An order without a known result ends it. Failures are reported here.
 */
async function closeFully(position: Position, first: OrderRequest | null, from: OrderFrom): Promise<boolean> {
  const reason = `${closeVerb(position)} ${marketName(position)} ${position.side}`;
  if (!first) {
    toast.error(`${reason}: size is below one lot`);
    return false;
  }
  let [order, left, why] = [first, position.size, "it only filled in part"];
  const giveUp = (because: string) => {
    toast.error(`${reason}: ${decimal(left, SIZE_DECIMALS_WITHOUT_LOT)} still open. ${because}`, { duration: Infinity });
    return false;
  };
  for (let i = 1; ; i++) {
    try {
      const result = await sendSettled(position.venue, order, from);
      if (result?.status === "filled") return true;
      left -= result?.filledSize ?? 0;
      why = result?.message ?? "it only filled in part";
    } catch (e) {
      const err = toErrorDto(e);
      if (!RETRYABLE.includes(err.kind)) {
        reportFailure(position, reason, order, err);
        return false;
      }
      why = err.message;
    }
    try {
      const { positions } = await source.account(position.venue);
      const now = positions.find((p) => p.symbol === position.symbol && p.side === position.side);
      left = Math.min(left, now?.size ?? 0);
    } catch {
      return giveUp("The venue can't be read right now, check it before you close again");
    }
    const next = left > 0 ? panicClose(position, left) : null;
    if (!next) return true;
    if (i >= CLOSE_TRIES) return giveUp(why);
    // a password covers exactly the order it was typed for
    if (asksPasswordPerSend() && !(await approved(reason, [[position.venue, next]]))) return giveUp(why);
    await wait(RETRY_MS * i);
    order = next;
  }
}

/** Market close of each position, one approval for all. Resolves to the count closed whole. */
export async function closeEach(positions: Position[], from: OrderFrom = "positions"): Promise<number> {
  const orders = positions.map((p) => panicClose(p, p.size));
  const listed = positions.flatMap((p, i): [Venue, OrderRequest][] => (orders[i] ? [[p.venue, orders[i]]] : []));
  if (positions.length === 0 || !(await approved(`Close ${plural(positions.length, "position")}`, listed))) return 0;
  const closed = (await Promise.all(positions.map((p, i) => closeFully(p, orders[i], from)))).filter(Boolean).length;
  if (closed > 0) playFill();
  return closed;
}

/** Reduce-only market close of every perp position (predictions need a sell per outcome). Resolves to the count closed. */
export async function closeAllPositions(positions: Position[], from: OrderFrom = "positions"): Promise<number> {
  const perps = positions.filter((p) => p.kind === "perp");
  const closed = await closeEach(perps, from);
  if (perps.length > 0) toast[closed === perps.length ? "success" : "info"](`Closed ${closed} of ${plural(perps.length, "position")}`);
  return closed;
}

/** null = it failed and was reported here. Venues without cancel-all count as zero; unconfirmed ones are flagged, never retried. */
export async function cancelOn(venue: Venue, reason: string, symbol: string | undefined, from: OrderFrom): Promise<number | null> {
  try {
    return await source.cancelAll(venue, symbol, from);
  } catch (e) {
    const err = toErrorDto(e);
    if (err.code === UNSUPPORTED) return 0;
    const where = `${reason} on ${VENUE_LABEL[venue]}`;
    if (err.kind === "unknown") toast.warning(`${where}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
    else toast.error(`${where} failed: ${err.message}`, { duration: Infinity });
    return null;
  }
}

/** Sets the given legs (missing = unchanged). Resolves true once the venue accepted. */
export async function setTpsl(position: Position, legs: Partial<Record<TpslLeg, TpSl>>, from: OrderFrom = "positions"): Promise<boolean> {
  const names = (Object.keys(legs) as TpslLeg[]).map((leg) => TPSL_LABEL[leg]).join(" / ");
  const reason = `Set ${names} ${marketName(position)} ${position.side}`;
  if (!(await approved(reason))) return false;
  try {
    await source.setPositionTpsl(position.venue, position.symbol, position.side, legs.takeProfit, legs.stopLoss, from);
    toast.success(reason);
    return true;
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check the position before trying again.`, { duration: Infinity });
    else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
    return false;
  }
}

/** Authorizes and cancels one order. Resolves true once the venue accepted. */
export async function cancelOrder(order: OpenOrder, reason: string, from: OrderFrom = "orders"): Promise<boolean> {
  if (!(await approved(reason))) return false;
  try {
    await source.cancelOrder(order.venue, order.symbol, order.venueOrderId, from);
    return true;
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
    else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
    return false;
  }
}

/** Removes a leg by cancelling its trigger rows. The caller confirms first when it is a stop-loss. */
export async function removeTpsl(position: Position, leg: TpslLeg): Promise<void> {
  const reason = `Remove ${TPSL_LABEL[leg]} ${marketName(position)} ${position.side}`;
  const orders = useAccount.getState().desk?.venues.flatMap((v) => v.openOrders) ?? [];
  // Phoenix gives every row of a leg one id
  const rows = new Map(findTpslRows(orders, position, leg).map((o) => [o.venueOrderId, o]));
  if (rows.size === 0) return void toast.error(`${reason}: trigger order not found`);
  for (const row of rows.values()) if (!(await cancelOrder(row, reason, "positions"))) return;
  toast.success(reason);
}

/** Cancels open orders on each venue; TP/SL legs stay. Resolves to the total count. */
export async function cancelAllOrders(venues: Venue[], symbol: string | undefined, from: OrderFrom): Promise<number> {
  const reason = symbol ? `Cancel all ${symbol} orders` : "Cancel all orders";
  if (venues.length === 0) return 0;
  const counts: (number | null)[] = [];
  if (venues.length > 1 && asksPasswordPerSend()) {
    // one approval signs one cancel-all, so each venue asks
    for (const v of venues) {
      if (!(await approved(`${reason} on ${VENUE_LABEL[v]}`))) break;
      counts.push(await cancelOn(v, reason, symbol, from));
    }
  } else {
    if (!(await approved(reason))) return 0;
    counts.push(...(await Promise.all(venues.map((v) => cancelOn(v, reason, symbol, from)))));
  }
  const total = counts.reduce<number>((sum, n) => sum + (n ?? 0), 0);
  const isDone = counts.length === venues.length && !counts.includes(null);
  // a failed venue has its own toast: no green "Cancelled 0" next to it
  if (total > 0) toast[isDone ? "success" : "info"](`Cancelled ${plural(total, "order")}`);
  else if (isDone) toast.info("No orders to cancel");
  return total;
}
