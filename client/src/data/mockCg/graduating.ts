import type { GraduationRow } from "@/model";
import type { DataSource } from "../source";
import { POOLS, addr } from "./tokens";

const curve = POOLS.find((p) => p.launchpad)!;
const now = () => Math.floor(Date.now() / 1000);
const clone = (tag: string, fdvUsd: number, graduationPct: number, completedAt?: number): GraduationRow => ({
  pool: { ...curve, address: addr(`${tag}Poo`), baseMint: addr(`${tag}Mint`), baseSymbol: tag.toUpperCase(), fdvUsd, launchpad: { graduationPct, completed: !!completedAt, completedAt } },
  graduationPct,
  completedAt,
});

export const graduating: Pick<DataSource, "graduating"> = {
  graduating: async (fdvMin = 30_000) =>
    [
      ...POOLS.filter((p) => p.launchpad).map((pool) => ({ pool, graduationPct: pool.launchpad!.graduationPct, completedAt: pool.launchpad!.completedAt })),
      clone("Nearly", 62_000, 96.4),
      clone("Halfway", 35_000, 51),
      clone("Grad", 88_000, 100, now() - 600),
    ].filter((r) => (r.pool.fdvUsd ?? 0) >= fdvMin),
};
