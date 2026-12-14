import type { SpotQuote } from "@/model";
import type { DataSource } from "../source";
import { overview } from "./tokens";

const USDC = "EPjFWdd5AufqSSqeM2qACyxTv7AWX2rdbVEjNxZr6TRq";
const QUOTE_TTL_S = 30;
/** All-in cost of the mock route, as a fraction of notional. */
const COST_FRAC = 0.004;

const quotes = new Map<string, SpotQuote>();

// On-device in the app (Rust): never goes through the CoinGecko mock switch.
export const spot: Pick<DataSource, "spotQuote" | "spotSwap"> = {
  async spotQuote({ mint, side, size }) {
    const px = overview(mint).priceUsd;
    const value = Number(size.value);
    const usd = size.unit === "usd" ? value : value * px;
    const quoteId = crypto.randomUUID();
    const buy = side === "buy";
    const costUsd = usd * COST_FRAC;
    const quote: SpotQuote = {
      inMint: buy ? USDC : mint,
      outMint: buy ? mint : USDC,
      inAmount: buy ? usd : usd / px,
      outAmount: buy ? (usd - costUsd) / px : usd - costUsd,
      inUsd: usd,
      outUsd: usd - costUsd,
      refPx: px,
      costUsd,
      priceImpactPct: String(COST_FRAC / 2),
      routeLabel: "Raydium",
      quoteId,
      expiresAt: Math.floor(Date.now() / 1000) + QUOTE_TTL_S,
    };
    quotes.set(quoteId, quote);
    return quote;
  },
  async spotSwap(quoteId) {
    const q = quotes.get(quoteId);
    quotes.delete(quoteId);
    if (!q || q.expiresAt * 1000 < Date.now()) throw { kind: "rejected", code: "quote_expired", message: "quote expired or used" };
    const buy = q.inMint === USDC;
    const filledSize = buy ? q.outAmount : q.inAmount;
    return { clientId: quoteId, venueOrderId: null, status: "filled", filledSize, avgPrice: (buy ? q.inUsd : q.outUsd) / filledSize, txSignature: null, message: null };
  },
};
