import type { GraduationRow, LaunchEvent } from "@/model";

const NEAR_PCT = 80;
const FRESH_SECS = 3_600;

/** Live G4 graduations win over the last poll, so a token leaves "near" before the next poll. */
export function radar(rows: GraduationRow[], live: LaunchEvent[], nowSecs: number) {
  const liveAt = new Map(live.filter((e) => e.kind === "launchpad_graduated").map((e) => [e.mint, e.at]));
  const merged = rows.map((r) => {
    const at = liveAt.get(r.pool.baseMint);
    return at !== undefined && r.completedAt === undefined ? { ...r, completedAt: at } : r;
  });
  return {
    near: merged.filter((r) => r.completedAt === undefined && !r.pool.launchpad?.completed && r.graduationPct >= NEAR_PCT).sort((a, b) => b.graduationPct - a.graduationPct),
    fresh: merged.filter((r) => r.completedAt !== undefined && r.completedAt >= nowSecs - FRESH_SECS).sort((a, b) => b.completedAt! - a.completedAt!),
  };
}

export const graduated = (wasNear: ReadonlySet<string>, fresh: GraduationRow[]) => fresh.filter((r) => wasNear.has(r.pool.baseMint));
