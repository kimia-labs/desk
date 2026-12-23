import type { WalletToken } from "@/gen";
import type { SpotQuote } from "@/model";
import type { DataSource } from "../source";
import { SOL_MINT, USDC_MINT } from "@/lib/risk/exposure";
import { swapSide } from "@/store/journal";
import { FARTCOIN, addr, overview } from "./tokens";

/** Same as the mock wallet page. */
const SOL_USD = 180;
const QUOTE_TTL_S = 30;
/** All-in cost of the mock route, as a fraction of notional. */
const COST_FRAC = 0.004;

const DECIMALS = 6;

const quotes = new Map<string, SpotQuote>();
/** Tokens in the mock wallet by mint; swaps move them. */
const held = new Map([[FARTCOIN, 1_250.5]]);

export const quoteOf = (quoteId: string) => quotes.get(quoteId);

/** Second token: no price. */
export const heldTokens = (): WalletToken[] => [
  ...[...held].filter(([, n]) => n > 0).map(([mint, amount]) => ({ mint, amount, usd: amount * overview(mint).priceUsd })),
  { mint: addr("NoPriceMint"), amount: 5, usd: null },
];

/** What a stored quote takes out of the wallet (negative: pays in). */
export function quotedMoney(quoteId: string) {
  const q = quotes.get(quoteId);
  const of = (mint: string) => (q?.inMint === mint ? q.inAmount : q?.outMint === mint ? -q.outAmount : 0);
  return { usdc: of(USDC_MINT), sol: of(SOL_MINT) };
}

// On-device in the app (Rust): never goes through the CoinGecko mock switch.
export const spot: Pick<DataSource, "spotQuote" | "spotSwap" | "spotBalance"> = {
  async spotQuote({ mint, side, size, slippageBps, money, spend }) {
    if (!(slippageBps >= 1 && slippageBps <= 2_000)) throw { kind: "rejected", code: "slippage_invalid", message: "slippage must be 1 to 2000 bps" };
    const px = overview(mint).priceUsd;
    const isSol = money === "sol";
    if (isSol && mint === SOL_MINT) throw { kind: "rejected", code: "mint_invalid", message: "SOL trades against USDC only" };
    const moneyMint = isSol ? SOL_MINT : USDC_MINT;
    const moneyPx = isSol ? SOL_USD : 1;
    const value = Number(size.value);
    const usd = side === "buy" && spend ? Number(spend) * moneyPx : size.unit === "usd" ? value : value * px;
    const quoteId = crypto.randomUUID();
    const buy = side === "buy";
    const costUsd = usd * COST_FRAC;
    const quote: SpotQuote = {
      inMint: buy ? moneyMint : mint,
      outMint: buy ? mint : moneyMint,
      inAmount: buy ? usd / moneyPx : usd / px,
      outAmount: buy ? (usd - costUsd) / px : (usd - costUsd) / moneyPx,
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
    const buy = swapSide(q).side === "buy";
    if (!buy && q.inAmount > (held.get(q.inMint) ?? 0) + 10 ** -DECIMALS) throw { kind: "rejected", code: "simulation_failed", message: "not enough tokens in the wallet" };
    const started = performance.now();
    await new Promise((r) => setTimeout(r, 400));
    const filledSize = buy ? q.outAmount : q.inAmount;
    const mint = buy ? q.outMint : q.inMint;
    held.set(mint, Math.max(0, (held.get(mint) ?? 0) + (buy ? filledSize : -filledSize)));
    return { clientId: quoteId, venueOrderId: null, status: "filled", filledSize, avgPrice: (buy ? q.inUsd : q.outUsd) / filledSize, txSignature: null, message: null, latencyMs: Math.round(performance.now() - started), feeUsd: 0.004 };
  },
  spotBalance: async (mint) => ({ amount: (held.get(mint) ?? 0).toFixed(DECIMALS), decimals: DECIMALS }),
};
