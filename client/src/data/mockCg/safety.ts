import type { DataSource } from "../source";
import { FARTCOIN, addr } from "./tokens";

const NOW = Math.floor(Date.now() / 1000);

export const safety: Pick<DataSource, "tokenSafety"> = {
  tokenSafety: async (mint) =>
    mint === FARTCOIN
      ? {
          mint,
          mintAuthority: "no",
          freezeAuthority: "no",
          honeypot: "no",
          isNsfw: false,
          devSold: "unknown",
          holders: 152_000,
          top10Pct: 24.1,
          top10Basis: "ex_pools",
          gtScore: 88,
          tokenAgeSecs: 420 * 86_400,
          liquidityUsd: 21_300_000,
          checkedAt: NOW,
        }
      : {
          mint,
          mintAuthority: "no",
          freezeAuthority: mint === addr("NearlyMint") ? "yes" : "no",
          honeypot: mint === addr("GradMint") ? "yes" : "unknown",
          devAddress: addr("SynthDev"),
          devHoldingPct: 7.5,
          devSold: "yes",
          top10Pct: 38,
          top10Basis: "incl_pools",
          gtScore: 18,
          tokenAgeSecs: 3_600,
          liquidityUsd: 31_000,
          checkedAt: NOW,
        },
};
