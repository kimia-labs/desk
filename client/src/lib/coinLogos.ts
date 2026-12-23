import { marketById } from "@/store/market";

export const hyperliquidLogo = (symbol: string) => `https://app.hyperliquid.xyz/coins/${symbol}.svg`;

/** Hyperliquid art that is black on transparent, so it vanishes on our dark panels. */
const BLACK_ART = new Set(["AR", "BIGTIME", "CFX", "DYM", "ETH", "GALA", "GOAT", "MEGA", "NEAR", "ONDO", "WLD", "XLM", "XRP"].map(hyperliquidLogo));
export const isBlackArt = (url: string) => BLACK_ART.has(url);

/**
 * Where to look for a coin's logo, best first. A given `src` is the only source ("" = none): a spot token's
 * name proves nothing, so a missing image must not fall back to a famous coin's logo.
 */
export function coinLogoUrls(symbol: string, src?: string): string[] {
  if (src !== undefined) return src ? [src] : [];
  const phoenix = marketById(`phoenix:${symbol}`)?.image;
  // kBONK = 1000 BONK, same logo
  const urls = [hyperliquidLogo(symbol.replace(/^k(?=[A-Z])/, "")), `https://app.pacifica.fi/imgs/tokens/${encodeURIComponent(symbol)}.svg`];
  return phoenix ? [phoenix, ...urls] : urls;
}
