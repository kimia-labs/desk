import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { limitExitOrder } from "@/lib/tradeActions";
import { authorize } from "@/lib/touchId";
import type { Market, OrderRequest, Position } from "@/model";
import { marketById } from "@/store/market";
import { summarizeBatch } from "@/widgets/order-ticket/orderTypes";

/** As typed: price and share of the position. */
export type Target = { price: string; pct: string };
type Sizing = Pick<Market, "lot" | "tick" | "decimals">;

export const TRAIL_MIN_PCT = 0.1;
export const TRAIL_MAX_PCT = 50;

const marketOf = (p: Position) => marketById(`${p.venue}:${p.symbol}`);
const nameOf = (p: Position) => `${marketOf(p)?.name ?? p.symbol} ${p.side}`;

export function targetsError(p: Position, targets: Target[], market: Sizing | undefined = marketOf(p)): string | null {
  const isLong = p.side === "long";
  if (targets.some((t) => !(Number(t.price) > 0))) return "Enter a price for each target";
  // on the wrong side of the market a limit would fill at once
  if (targets.some((t) => (isLong ? Number(t.price) <= p.mark : Number(t.price) >= p.mark))) return `Targets must be ${isLong ? "above" : "below"} the mark price`;
  if (targets.some((t) => !(Number(t.pct) > 0))) return "Enter a share for each target";
  if (targets.reduce((sum, t) => sum + Number(t.pct), 0) > 100) return "Targets add up to more than 100%";
  if (targetOrders(p, targets, market) === null) return "A target is smaller than one lot";
  return null;
}

/** Reduce-only GTC limits, sizes floored to the lot; null if one floors to nothing. */
export function targetOrders(p: Position, targets: Target[], market: Sizing | undefined = marketOf(p)): OrderRequest[] | null {
  const orders = targets.map((t) => limitExitOrder(p, Number(t.price), Number(t.pct) / 100, market));
  return orders.every((o) => o !== null) ? orders : null;
}

/** True when every target rests. */
export async function placeTargets(p: Position, targets: Target[]): Promise<boolean> {
  const orders = targetOrders(p, targets);
  const reason = `Place ${targets.length} take-profits on ${nameOf(p)}`;
  if (!orders || !(await authorize(reason))) return false;
  try {
    const batch = summarizeBatch(await source.placeOrders(p.venue, orders, "positions"), orders.map((o) => o.clientId));
    if (batch.unknownIds.length > 0) toast.warning(`${batch.unknownIds.length} of ${orders.length} targets not confirmed. Check open orders before placing them again.`, { duration: Infinity });
    if (batch.failed > 0) toast.error(`${batch.failed} of ${orders.length} targets failed: ${batch.firstError?.message}`, { duration: Infinity });
    if (batch.placed === orders.length) toast.success(`${orders.length} take-profits placed on ${nameOf(p)}`);
    return batch.placed === orders.length;
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
    else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
    return false;
  }
}

export async function startTrail(p: Position, pct: number): Promise<boolean> {
  const reason = `Trail ${nameOf(p)} by ${pct}%`;
  if (!(await authorize(reason))) return false;
  try {
    await source.algoStart({
      venue: p.venue,
      symbol: p.symbol,
      side: p.side === "long" ? "sell" : "buy",
      size: String(p.size),
      reduceOnly: true,
      kind: { type: "trail", distanceBps: Math.round(pct * 100) },
    });
    toast.success(`${reason}: running. Follow it in Algos.`);
    return true;
  } catch (e) {
    toast.error(`${reason} failed: ${toErrorDto(e).message}`, { duration: Infinity });
    return false;
  }
}
