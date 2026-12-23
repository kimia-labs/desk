import type { SpotBalance, TwapRequest } from "@/gen";
import { DEFAULT_LOT, DEFAULT_SLIPPAGE_BPS, decimal, minOrderSize, minOrderText, priceError, sizeError, stepDecimals } from "@/lib/trading";
import { pairOf } from "@/lib/venueSpot";
import type { Market, OrderRequest, OrderSide } from "@/model";
import { venueTwapError } from "./orderTypes";

// Orders on a venue's own spot book. They never carry leverage, reduce-only or TP/SL: none exist there.

export type SpotDraft = { side: OrderSide; type: "market" | "limit" | "twap"; size: string; limit: string; minutes: string; randomize: boolean };
export type SpotContext = { market: Market; /** best price on the other side, else the last */ taker: number; balances?: SpotBalance[] };

/** The coin that is spent: dollars for a buy, the coin itself for a sell. */
export function spending(side: OrderSide, { market, balances }: SpotContext): { token: string; free: number | undefined } {
  const { base, quote } = pairOf(market);
  const held = balances?.find((b) => (side === "buy" ? b.token === quote : b.symbol === market.symbol));
  return { token: side === "buy" ? quote : base, free: balances && Math.max(0, (held?.total ?? 0) - (held?.held ?? 0)) };
}

export const spotPrice = (d: SpotDraft, c: SpotContext) => (d.type === "limit" ? Number(d.limit) || 0 : c.taker);

export function spotError(d: SpotDraft, c: SpotContext): string | null {
  const { market } = c;
  const size = Number(d.size) || 0;
  const { base } = pairOf(market);
  if (d.type === "limit") {
    if (!(Number(d.limit) > 0)) return "Enter a limit price";
    const bad = priceError(Number(d.limit), market.tick, "Limit price");
    if (bad) return bad;
  }
  const price = spotPrice(d, c);
  if (!(price > 0)) return "Waiting for a price";
  if (size <= 0) return "Enter a size";
  const minOrder = minOrderSize(market, price);
  if (size < minOrder) return minOrderText(minOrder, base, price);
  const bad = sizeError(size, { minOrder, lot: market.lot, symbol: base }) ?? (d.type === "twap" ? venueTwapError(d.minutes) : null);
  if (bad) return bad;
  const { token, free } = spending(d.side, c);
  // the fee comes out of what is received
  return free !== undefined && (d.side === "buy" ? size * price : size) > free * (1 + 1e-9) ? `Not enough ${token}` : null;
}

const sizeText = (d: SpotDraft, m: Market) => decimal(Number(d.size), stepDecimals(m.lot ?? DEFAULT_LOT, 6));

export function spotOrder(d: SpotDraft, m: Market, clientId: string): OrderRequest {
  return {
    clientId,
    symbol: m.symbol,
    side: d.side,
    kind: d.type === "limit" ? { type: "limit", price: decimal(Number(d.limit), stepDecimals(m.tick, m.decimals)), tif: "gtc" } : { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS },
    size: { unit: "base", value: sizeText(d, m) },
    reduceOnly: false,
  };
}

export const spotTwap = (d: SpotDraft, m: Market): TwapRequest => ({ symbol: m.symbol, side: d.side, size: sizeText(d, m), minutes: Number(d.minutes), reduceOnly: false, randomize: d.randomize });
