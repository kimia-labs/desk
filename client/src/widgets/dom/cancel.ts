import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { plural } from "@/lib/tradeActions";
import { authorize } from "@/lib/touchId";
import type { OpenOrder } from "@/model";

/** Authorizes once, cancels each order; an unconfirmed cancel is flagged, never retried. */
export async function cancelOrders(orders: OpenOrder[], reason: string): Promise<void> {
  if (orders.length === 0) return void toast.info(`${reason}: no orders`);
  if (!(await authorize(reason))) return void toast.info(`${reason}: cancelled`);
  const results = await Promise.allSettled(orders.map((o) => source.cancelOrder(o.venue, o.symbol, o.venueOrderId, "ladder")));
  const failures = results.flatMap((r) => (r.status === "rejected" ? [toErrorDto(r.reason)] : []));
  const done = orders.length - failures.length;
  if (done > 0) toast.success(`${reason}: cancelled ${plural(done, "order")}`);
  if (failures.some((e) => e.kind === "unknown")) toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
  const failed = failures.find((e) => e.kind !== "unknown");
  if (failed) toast.error(`${reason} failed: ${failed.message}`, { duration: Infinity });
}
