import type { PoolInfo } from "@/model";

// Synthetic addresses; no import from ./tokens (it imports this file).
const addr = (tag: string) => tag.padEnd(44, "1");
const SOL = "So11111111111111111111111111111111111111112";
const NOW = Math.floor(Date.now() / 1000);

const pool = (tag: string, symbol: string, priceUsd: number, volume24hUsd: number, reserveUsd: number, change24h: number): PoolInfo => ({
  address: addr(`${tag}Poo`),
  dex: "virtuals-solana",
  name: `${symbol} / SOL`,
  baseMint: addr(`${tag}Mint`),
  baseSymbol: symbol,
  quoteMint: SOL,
  quoteSymbol: "SOL",
  priceUsd,
  reserveUsd,
  fdvUsd: priceUsd * 1_000_000_000,
  volume24hUsd,
  change24h,
  createdAt: NOW - 40 * 86_400,
});

/** Top volume first, matching `h24_volume_usd_desc`. */
export const VIRTUALS_POOLS: PoolInfo[] = [
  pool("VirtAgentA", "AGENTA", 0.0123, 2_400_000, 610_000, 0.084),
  pool("VirtAgentB", "AGENTB", 0.00041, 380_000, 95_000, -0.121),
  pool("VirtAgentC", "AGENTC", 0.0000072, 21_000, 8_800, 0.012),
];
