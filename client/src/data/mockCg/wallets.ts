import type { DataSource } from "../source";
import { BONK, FARTCOIN, addr } from "./tokens";

/** Synthetic: never a real person's wallet. */
export const WALLET = addr("SynthWa11et");

export const wallets: Pick<DataSource, "walletHoldings" | "walletPnl"> = {
  walletHoldings: async () => ({
    totalValueUsd: 12_840,
    rows: [
      { mint: "So11111111111111111111111111111111111111112", symbol: "SOL", name: "Solana", amount: 42.5, priceUsd: 180, valueUsd: 7_650 },
      { mint: FARTCOIN, symbol: "FARTCOIN", name: "Fartcoin", amount: 5_000, priceUsd: 0.82, valueUsd: 4_100 },
      { mint: BONK, symbol: "Bonk", name: "Bonk", amount: 60_000_000, priceUsd: 0.0000182, valueUsd: 1_090 },
    ],
  }),
  walletPnl: async (address) => ({
    address,
    realizedUsd: 3_210,
    unrealizedUsd: -420,
    tokens: [
      { mint: FARTCOIN, symbol: "FARTCOIN", realizedUsd: 2_900, unrealizedUsd: -310, avgBuyUsd: 0.61, avgSellUsd: 0.94, boughtUsd: 9_000, soldUsd: 8_200, buys: 14, sells: 9 },
      { mint: BONK, symbol: "Bonk", realizedUsd: 310, unrealizedUsd: -110, avgBuyUsd: 0.000019, boughtUsd: 1_500, soldUsd: 600, buys: 3, sells: 1 },
    ],
  }),
};
