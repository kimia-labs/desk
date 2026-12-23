import type { DataSource } from "../source";

export const sector: Pick<DataSource, "sectors"> = {
  sectors: async () => [
    { id: "meme-token", name: "Meme", marketCapUsd: 62_000_000_000, change24h: 0.042, volume24hUsd: 7_100_000_000, top3: ["dogecoin", "shiba-inu", "pepe"] },
    { id: "solana-meme-coins", name: "Solana Meme", marketCapUsd: 11_000_000_000, change24h: 0.068, volume24hUsd: 1_900_000_000, top3: ["bonk", "dogwifcoin", "fartcoin"] },
    { id: "real-world-assets-rwa", name: "RWA", marketCapUsd: 24_000_000_000, change24h: -0.013, volume24hUsd: 1_200_000_000, top3: ["chainlink", "ondo-finance", "mantra-dao"] },
  ],
};
