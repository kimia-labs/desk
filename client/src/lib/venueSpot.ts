import { hyperliquidLogo } from "@/lib/coinLogos";
import type { Market } from "@/model";

// Spot has two shapes: a Solana token (keyed by mint, bought with a swap) and a coin on a venue's
// own order book (Hyperliquid: "@107", named "HYPE/USDC"). Neither has leverage, reduce-only or a
// liquidation price.

/** A Solana token: `symbol` is its mint. */
export const isToken = (m: Pick<Market, "kind" | "venue">) => m.kind === "spot" && m.venue === "solana";
/** A coin on a venue's own spot book. */
export const isVenueSpot = (m: Pick<Market, "kind" | "venue">) => m.kind === "spot" && m.venue !== "solana";

/** "HYPE" and "USDC" of "HYPE/USDC". */
export function pairOf(m: Pick<Market, "name">): { base: string; quote: string } {
  const [base, quote = "USDC"] = m.name.split("/");
  return { base, quote };
}

/** Hyperliquid's own coins, and Unit's versions of others (checked in its spotMeta, Dec 2026). A name there is taken once, so these are safe. */
const SPOT_COINS: Record<string, string> = {
  HYPE: "HYPE", PURR: "PURR", UBTC: "BTC", UETH: "ETH", USOL: "SOL", UFART: "FARTCOIN", UPUMP: "PUMP", UUUSPX: "SPX", UBONK: "BONK", UENA: "ENA",
  UXPL: "XPL", UWLD: "WLD", UDZ: "2Z", UMON: "MON", UMEGA: "MEGA", UZEC: "ZEC", UVIRT: "VIRTUAL", UAVAX: "AVAX",
};

/** Logo for a market. Anyone can name a spot coin "BTC", so its name alone must not bring up that coin's logo. */
export function iconOf(m: Market): { symbol: string; src?: string } {
  if (!isVenueSpot(m)) return { symbol: m.symbol, src: m.image };
  const { base } = pairOf(m);
  const known = m.venue === "hyperliquid" ? SPOT_COINS[base] : undefined;
  return { symbol: base, src: m.image ?? (known ? hyperliquidLogo(known) : "") };
}
