import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import type { VenueTwap } from "@/gen";
import { formatNumber } from "@/lib/format";
import { approved, isCancellable } from "@/lib/tradeActions";
import { pairOf } from "@/lib/venueSpot";
import { VENUE_LABEL, type Desk, type Venue } from "@/model";
import { marketById } from "@/store/market";

// TWAPs a venue runs itself (Hyperliquid). Desk only shows and stops them: they go on while it is closed.

export const twapsOf = (desk: Desk | null): VenueTwap[] => desk?.venues.flatMap((v) => v.twaps ?? []) ?? [];

/** "TWAP Buy 2 SOL" */
export function twapName(t: VenueTwap): string {
  const market = marketById(`${t.venue}:${t.symbol}`);
  return `TWAP ${t.side === "buy" ? "Buy" : "Sell"} ${formatNumber(t.size, t.size < 1 ? 4 : 2)} ${market?.kind === "spot" ? pairOf(market).base : t.symbol}`;
}

/** Filled share, 0 to 100. */
export const twapProgress = (t: VenueTwap) => (t.size > 0 ? Math.min(100, (t.filled / t.size) * 100) : 0);

export function twapTimeLeft(t: VenueTwap, now: number): string {
  const minutes = Math.ceil((t.startedAt + t.minutes * 60_000 - now) / 60_000);
  if (minutes <= 0) return "ending";
  return minutes < 60 ? `${minutes}m left` : `${Math.floor(minutes / 60)}h ${minutes % 60}m left`;
}

/** What a cancel-all takes: open orders, and TWAPs the venue runs. */
export function cancelTargets(desk: Desk | null, symbol?: string): { count: number; venues: Venue[] } {
  const orders = desk?.venues.flatMap((v) => v.openOrders).filter(isCancellable) ?? [];
  const all = [...orders, ...twapsOf(desk)].filter((o) => symbol === undefined || o.symbol === symbol);
  return { count: all.length, venues: [...new Set(all.map((o) => o.venue))] };
}

export async function cancelVenueTwap(t: VenueTwap): Promise<void> {
  if (!(await approved(`Cancel ${twapName(t)}`))) return;
  try {
    await source.venueTwapCancel(t.venue, t.symbol, t.id);
    toast.success(`Cancelled ${twapName(t)}`);
  } catch (e) {
    toast.error(`Not cancelled. ${twapName(t)} on ${VENUE_LABEL[t.venue]}: ${toErrorDto(e).message}`, { duration: Infinity });
  }
}
