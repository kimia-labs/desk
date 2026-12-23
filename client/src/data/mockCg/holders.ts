import type { DataSource } from "../source";
import { POOLS, addr } from "./tokens";

const NOW = Math.floor(Date.now() / 1000);
const PUMP = POOLS.find((p) => p.baseSymbol === "MOCKPUMP")!;
/** The mock pump token's dev (see safety.ts) sold: drives the dev-sell alert. */
const devSell = { tx: addr("SynthTxDev"), pool: PUMP.address, dex: PUMP.dex, kind: "sell", fromMint: PUMP.baseMint, toMint: PUMP.quoteMint, fromAmount: 40_000_000, toAmount: 12, usd: 2_200, at: NOW - 300, anomalous: false } as const;

export const holders: Pick<DataSource, "tokenHolders" | "topTraders" | "walletTrades"> = {
  tokenHolders: async (mint) => ({
    count: 152_000,
    top: [
      { address: POOLS.find((p) => p.baseMint === mint)?.address ?? addr("SynthPoo"), label: "Pool", pct: 9.8, amount: 98_000_000, isPool: true },
      { address: addr("SynthHo1derA"), pct: 3.1, amount: 31_000_000 },
      { address: addr("SynthHo1derB"), label: "CEX", pct: 2.4, amount: 24_000_000 },
    ],
    distribution: { top10: 24.1, top11to20: 6.2, top21to40: 5.1, rest: 64.6 },
    history: Array.from({ length: 7 }, (_, i) => ({ at: NOW - (6 - i) * 86_400, count: 150_000 + i * 300 })),
  }),
  topTraders: async () => [
    { address: addr("SynthTraderA"), realizedPnlUsd: 412_000, unrealizedPnlUsd: 18_000, balance: 2_100_000, avgBuyUsd: 0.21, avgSellUsd: 0.74, buys: 31, sells: 22 },
    { address: addr("SynthTraderB"), label: "Smart money", realizedPnlUsd: 96_000, unrealizedPnlUsd: -4_000, balance: 0, avgBuyUsd: 0.4, avgSellUsd: 0.9, buys: 8, sells: 8 },
  ],
  walletTrades: async (address) => ({
    rows: address === addr("SynthDev") ? [devSell] : [
      { tx: addr("SynthTxW1"), pool: POOLS[0].address, dex: "raydium", kind: "buy", fromMint: POOLS[0].quoteMint, toMint: POOLS[0].baseMint, fromAmount: 25, toAmount: 5_490, usd: 4_500, at: NOW - 600, anomalous: false },
      { tx: addr("SynthTxW2"), pool: POOLS[0].address, dex: "raydium", kind: "sell", fromMint: POOLS[0].baseMint, toMint: POOLS[0].quoteMint, fromAmount: 2_000, toAmount: 9.1, usd: 1_640, at: NOW - 7_200, anomalous: false },
    ],
  }),
};
