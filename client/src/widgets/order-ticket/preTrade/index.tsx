import type { Market, OrderSide, SpotQuote } from "@/model";

// Placeholder for slice #70. Advisory only: it never blocks submit.

/** `size` in base units; spot passes its live Jupiter `quote` for the all-in cost. */
export function PreTradeCheck(_: { market: Market; side: OrderSide; size: number; price: number; quote?: SpotQuote }) {
  return null;
}
