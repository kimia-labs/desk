import { create } from "zustand";
import { source } from "@/data/source";
import type { SpotOrder } from "@/gen";

/** Rust owns the orders; this is the last read of the wallet's list. */
export const useSpotOrders = create<{ orders: SpotOrder[] }>(() => ({ orders: [] }));

export async function refreshSpotOrders(): Promise<SpotOrder[]> {
  const orders = await source.spotOrders();
  useSpotOrders.setState({ orders });
  return orders;
}

export const isOpenOrder = (o: SpotOrder) => o.status === "waiting" || o.status === "sending" || o.status === "unknown";
/** What Panic and "cancel all" end; stop-losses go on, they only protect. */
export const isStoppable = (o: SpotOrder) => o.status === "waiting" && o.kind !== "stop_loss";
