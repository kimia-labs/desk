import type { PoolTrade } from "@/model";
import type { DataSource } from "../source";
import { POOLS, addr } from "./tokens";

const TRADERS = ["SynthWha1eA", "SynthWha1eB", "SynthTraderC"].map(addr);

export const whale: Pick<DataSource, "poolTrades"> = {
  async poolTrades(pool, minUsd = 0) {
    const price = POOLS.find((p) => p.address === pool)?.priceUsd ?? 1;
    const now = Date.now();
    const rows: PoolTrade[] = [120_000, 4_200, 38_000, 900, 61_000].map((usd, i) => ({
      tx: addr(`SynthTx${i + 1}`),
      pool,
      side: i % 2 ? "sell" : "buy",
      priceUsd: price,
      amountBase: usd / price,
      usd,
      trader: TRADERS[i % TRADERS.length],
      at: now - i * 45_000,
    }));
    return rows.filter((t) => t.usd >= minUsd);
  },
};
