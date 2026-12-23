import type { DataSource } from "../source";

export const news: Pick<DataSource, "cgNews" | "insights"> = {
  cgNews: async () => {
    const now = Date.now();
    return [
      { id: "cg-mock-1", source: "CoinGecko", title: "Solana DEX volume tops weekly high (mock)", url: "https://www.coingecko.com/en/news", coins: ["SOL"], publishedAt: now - 1_800_000 },
      { id: "cg-mock-2", source: "CoinGecko", title: "Memecoin sector leads 24h gains (mock)", url: "https://www.coingecko.com/en/news", coins: ["BONK", "FARTCOIN"], publishedAt: now - 7_200_000 },
    ];
  },
  insights: async () => [{ title: "Meme rotation (mock)", body: "Solana memes outpaced majors over the last day.", at: Math.floor(Date.now() / 1000) - 3_600 }],
};
