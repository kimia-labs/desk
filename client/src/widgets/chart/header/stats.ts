import type { Market } from "@/model";

const PERP_QUOTE = "USDC";

/** Header title: "BTC-USDC" for perps; the venue's own name otherwise (prediction question, spot pair). */
export const headerTitle = (market: Pick<Market, "kind" | "symbol" | "name">) =>
  market.kind === "perp" ? `${market.symbol}-${PERP_QUOTE}` : market.name;

/** 24h absolute change from the last price and the fractional change (0.05 = +5%). */
export const changeAbs = (last: number, change24h: number) => last - last / (1 + change24h);

const pad = (n: number) => String(n).padStart(2, "0");

/** Remaining ms → "HH:MM:SS", clamped at zero. */
export function formatHms(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${pad(Math.floor(s / 3600))}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`;
}
