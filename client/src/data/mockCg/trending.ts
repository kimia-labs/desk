import type { DataSource } from "../source";
import { POOLS } from "./tokens";

export const trending: Pick<DataSource, "trendingPools"> = {
  trendingPools: async () => [...POOLS].sort((a, b) => (b.change24h ?? 0) - (a.change24h ?? 0)),
};
