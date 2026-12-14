import type { DataSource } from "../source";
import { POOLS } from "./tokens";

export const graduating: Pick<DataSource, "graduating"> = {
  graduating: async (fdvMin = 30_000) =>
    POOLS.filter((p) => p.launchpad && (p.fdvUsd ?? 0) >= fdvMin).map((pool) => ({
      pool,
      graduationPct: pool.launchpad!.graduationPct,
      completedAt: pool.launchpad!.completedAt,
    })),
};
