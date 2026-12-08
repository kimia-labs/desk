import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { formatCents, formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { DEFAULT_SLIPPAGE_BPS, decimal, orderOutcome, stepDecimals } from "@/lib/trading";
import {
  VENUE_LABEL,
  type ErrorDto,
  type Market,
  type OpenOrder,
  type OrderRequest,
  type OrderResult,
  type Position,
  type TpSl,
  type Venue,
} from "@/model";
import { useAccount } from "@/store/account";
import { marketById } from "@/store/market";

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
export const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

export type TpslLeg = "takeProfit" | "stopLoss";
export const TPSL_LABEL: Record<TpslLeg, string> = { takeProfit: "TP", stopLoss: "SL" };

/** Trigger row of a position's TP / SL in openOrders, else null. */
export function tpslLegOf(order: OpenOrder): TpslLeg | null {
  if (order.triggerPrice === undefined) return null;
  if (order.orderType.startsWith("take_profit")) return "takeProfit";
  if (order.orderType.startsWith("stop")) return "stopLoss";
  return null;
}

export function findTpslRow(orders: OpenOrder[], position: Position, leg: TpslLeg): OpenOrder | undefined {
  return orders.find((o) => o.venue === position.venue && o.symbol === position.symbol && tpslLegOf(o) === leg);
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
  const size = floorToLot(position.size * fraction, market?.lot);
  if (Number(size) === 0) return null;
  return {
    clientId: crypto.randomUUID(),
    symbol: position.symbol,
    ...closingSide(position),
    kind: { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS },
    size: { unit: "base", value: size },
  };
}

/**
 * Reduce-only GTC limit for the whole perp position at `bestPrice` (caller picks the book side).
 * null for predictions or a size below one lot.
 */
export function limitAtBestOrder(position: Position, bestPrice: number, market: Sizing | undefined = marketOf(position)): OrderRequest | null {
  const close = position.kind === "perp" ? closeOrder(position, 1, market) : null;
  if (!close) return null;
  const price = decimal(bestPrice, stepDecimals(market?.tick, market?.decimals ?? 2));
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

export function reportClose(position: Position, reason: string, result: OrderResult, requested = position.size) {
  const price = result.avgPrice ?? position.mark;
  const at = position.kind === "prediction" ? formatCents(price) : formatNumber(price, marketOf(position)?.decimals ?? 2);
  const o = orderOutcome(result, reason, requested, at);
  toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
  if (isFill(result)) playFill();
}

/** Venue never confirmed: close may have landed. Sticky until user asks orderStatus; never auto-retried. */
export function checkClose(position: Position, reason: string, clientId: string, requested = position.size) {
  toast.warning(`${reason}: not confirmed. Check before closing again.`, {
    duration: Infinity,
    action: {
      label: "Check",
      onClick: async () => {
        try {
          const result = await source.orderStatus(position.venue, clientId);
          if (result === null) toast.error(`${reason} didn't go through. Nothing was filled.`);
          else reportClose(position, reason, result, requested);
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

// ---- runners ----

async function approved(reason: string) {
  if (await authorize(reason)) return true;
  toast.info(`${reason}: cancelled`);
  return false;
}

/** Places the order; failures are reported here and resolve to null. */
async function send(position: Position, reason: string, order: OrderRequest): Promise<OrderResult | null> {
  try {
    return await source.placeOrder(position.venue, order);
  } catch (e) {
    reportFailure(position, reason, order, toErrorDto(e));
    return null;
  }
}

async function sendAndReport(position: Position, reason: string, order: OrderRequest) {
  const result = await send(position, reason, order);
  if (result) reportClose(position, reason, result, sizeOf(order));
  return result;
}

async function authorizeAndSend(position: Position, reason: string, order: OrderRequest | null) {
  if (!order) return void toast.error(`${reason}: size is below one lot`);
  if (await approved(reason)) await sendAndReport(position, reason, order);
}

export async function closePosition(position: Position, fraction = 1): Promise<void> {
  const share = fraction < 1 ? ` ${Math.round(fraction * 100)}%` : "";
  const reason = `${closeVerb(position)}${share} ${marketName(position)} ${position.side}`;
  await authorizeAndSend(position, reason, closeOrder(position, fraction));
}

export async function placeLimitAtBest(position: Position, bestPrice: number): Promise<void> {
  await authorizeAndSend(position, `Limit close ${marketName(position)} ${position.side}`, limitAtBestOrder(position, bestPrice));
}

/** Never opens the other side unless the close fully filled. */
export async function reversePosition(position: Position): Promise<void> {
  const name = marketName(position);
  const reason = `Reverse ${name} ${position.side}`;
  const orders = reverseOrders(position);
  if (!orders) return void toast.error(`${reason}: not possible for this position`);
  if (!(await approved(reason))) return;
  const [close, open] = orders;
  const closed = await sendAndReport(position, `Close ${name} ${position.side}`, close);
  if (closed?.status !== "filled") return;
  await sendAndReport(position, `Open ${name} ${position.side === "long" ? "short" : "long"}`, open);
}

/** Closes one position for closeAllPositions: only non-fill outcomes get their own toast. */
async function closeQuietly(position: Position): Promise<boolean> {
  const reason = `Close ${marketName(position)} ${position.side}`;
  const order = closeOrder(position);
  if (!order) {
    toast.error(`${reason}: size is below one lot`);
    return false;
  }
  const result = await send(position, reason, order);
  if (!result) return false;
  if (!isFill(result)) reportClose(position, reason, result, sizeOf(order));
  return isFill(result);
}

/** Reduce-only market close of every perp position (predictions need a sell per outcome). Resolves to the count closed. */
export async function closeAllPositions(positions: Position[]): Promise<number> {
  const perps = positions.filter((p) => p.kind === "perp");
  if (perps.length === 0 || !(await approved(`Close ${plural(perps.length, "position")}`))) return 0;
  const closed = (await Promise.all(perps.map(closeQuietly))).filter(Boolean).length;
  if (closed > 0) playFill();
  toast[closed === perps.length ? "success" : "info"](`Closed ${closed} of ${plural(perps.length, "position")}`);
  return closed;
}

/** Venues without cancel-all count as zero; unconfirmed ones are flagged, never retried. */
async function cancelOn(venue: Venue, reason: string, symbol?: string): Promise<number> {
  try {
    return await source.cancelAll(venue, symbol);
  } catch (e) {
    const err = toErrorDto(e);
    if (err.code === UNSUPPORTED) return 0;
    const where = `${reason} on ${VENUE_LABEL[venue]}`;
    if (err.kind === "unknown") toast.warning(`${where}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
    else toast.error(`${where} failed: ${err.message}`, { duration: Infinity });
    return 0;
  }
}

/** Sets the given legs (missing = unchanged). Resolves true once the venue accepted. */
export async function setTpsl(position: Position, legs: Partial<Record<TpslLeg, TpSl>>): Promise<boolean> {
  const names = (Object.keys(legs) as TpslLeg[]).map((leg) => TPSL_LABEL[leg]).join(" / ");
  const reason = `Set ${names} ${marketName(position)} ${position.side}`;
  if (!(await approved(reason))) return false;
  try {
    await source.setPositionTpsl(position.venue, position.symbol, position.side, legs.takeProfit, legs.stopLoss);
    toast.success(reason);
    return true;
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check the position before trying again.`, { duration: Infinity });
    else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
    return false;
  }
}

/** Removes a leg by cancelling its trigger row. */
export async function removeTpsl(position: Position, leg: TpslLeg): Promise<void> {
  const reason = `Remove ${TPSL_LABEL[leg]} ${marketName(position)} ${position.side}`;
  const orders = useAccount.getState().desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const row = findTpslRow(orders, position, leg);
  if (!row) return void toast.error(`${reason}: trigger order not found`);
  try {
    await source.cancelOrder(row.venue, row.symbol, row.venueOrderId);
    toast.success(reason);
  } catch (e) {
    toast.error(`${reason} failed: ${toErrorDto(e).message}`);
  }
}

/** Cancels open orders (TP/SL legs may stay, venue-dependent) on each venue. Resolves to the total count. */
export async function cancelAllOrders(venues: Venue[], symbol?: string): Promise<number> {
  const reason = symbol ? `Cancel all ${symbol} orders` : "Cancel all orders";
  if (venues.length === 0 || !(await approved(reason))) return 0;
  const total = (await Promise.all(venues.map((v) => cancelOn(v, reason, symbol)))).reduce((sum, n) => sum + n, 0);
  toast.success(`Cancelled ${plural(total, "order")}`);
  return total;
}
