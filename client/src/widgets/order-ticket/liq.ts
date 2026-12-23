import { formatNumber } from "@/lib/format";
import { estLiq, maintMarginOf, type PerpSide } from "@/lib/trading";
import type { Market, Position, Venue } from "@/model";
import { useAccount } from "@/store/account";
import { marginModeOf } from "@/store/marginMode";
import { findMarket } from "@/store/market";

type Order = Pick<Parameters<typeof estLiq>[0], "symbol" | "side" | "size" | "price" | "feeUsd" | "mode" | "leverage">;
const estimate = (venue: Venue, order: Order) =>
  estLiq({
    account: useAccount.getState().desk?.venues.find((v) => v.venue === venue),
    maintOf: (symbol) => maintMarginOf(findMarket({ venue, symbol })),
    ...order,
  });

/**
 * Est. liquidation price of the whole position after this order: null = no price liquidates it, undefined = can't tell.
 * `leverage`: what the order really goes out at (undefined = not known); it only counts on isolated margin.
 */
export function liqAfter(market: Market, side: PerpSide, size: number, price: number, feeUsd: number, leverage?: number): number | null | undefined {
  const mode = marginModeOf(market);
  if (!(size > 0) || !mode) return undefined;
  return estimate(market.venue, { symbol: market.symbol, side, size, price, feeUsd, mode, leverage });
}

export function liqText(market: Market, side: PerpSide, size: number, price: number, feeUsd: number, leverage?: number): string {
  const liq = liqAfter(market, side, size, price, feeUsd, leverage);
  if (liq === undefined) return "—";
  return liq === null ? "None" : formatNumber(liq, market.decimals);
}

/** The venue's liquidation price for an open position, else our estimate. */
export const liqOfHeld = (p: Position) => p.liqPx || estimate(p.venue, { symbol: p.symbol, side: p.side as PerpSide, size: 0, price: p.mark });
