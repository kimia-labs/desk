import type { LaunchEvent, TokenSafety } from "@/model";

/** Dex id to chip label; mirrors `LAUNCHPADS` in server/src/coingecko/routes/launch.rs. */
export const LAUNCHPADS: Record<string, string> = {
  "pump-fun": "pump.fun",
  pumpswap: "PumpSwap",
  "raydium-launchlab": "LaunchLab",
  "letsbonk-fun": "LetsBonk",
  "meteora-dbc": "Meteora DBC",
  "boop-fun": "Boop",
  moonshot: "Moonshot",
  moonit: "Moonit",
  "bags-fm": "Bags",
  heaven: "Heaven",
  "virtuals-solana": "Virtuals",
};

const LOW_SCORE = 20;
const KEPT = 100;

// shortcut: score/nsfw only come from per-mint token info (credits each); no row source fills them yet.
export type Row = LaunchEvent & Partial<Pick<TokenSafety, "gtScore" | "isNsfw">>;
export type Filter = { dexes?: string[]; hideNsfw?: boolean; hideLowScore?: boolean };

/** Live rows win over backfill for the same mint; launchpads only, newest first. */
export function feed(live: Row[], backfill: Row[], f: Filter): Row[] {
  const byMint = new Map<string, Row>();
  for (const r of [...backfill, ...live]) byMint.set(r.mint, r);
  return [...byMint.values()]
    .filter((r) => r.dex !== undefined && r.dex in LAUNCHPADS && (!f.dexes?.length || f.dexes.includes(r.dex)))
    .filter((r) => !(f.hideNsfw && r.isNsfw) && !(f.hideLowScore && r.gtScore !== undefined && r.gtScore < LOW_SCORE))
    .sort((a, b) => b.at - a.at)
    .slice(0, KEPT);
}
