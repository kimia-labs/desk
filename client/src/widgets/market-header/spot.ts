import { source } from "@/data/source";
import { formatCompactUsd, formatTimeAgo } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import type { TokenOverview } from "@/model";

const OVERVIEW_POLL_MS = 60_000;
const NONE = "—";

/** FDV, liquidity and age move slowly: one tokenOverview a minute. */
export const useTokenOverview = (mint: string) => usePoll(() => source.tokenOverview(mint), OVERVIEW_POLL_MS, [mint]).data;

const usd = (v?: number) => (v === undefined ? NONE : formatCompactUsd(v));

export function spotStats(o: TokenOverview | undefined, now = Date.now()) {
  return [
    { label: "FDV", hint: "Fully diluted value: price × total supply.", value: usd(o?.fdvUsd) },
    { label: "Liquidity", hint: "USD reserves across the token's pools.", value: usd(o?.liquidityUsd) },
    { label: "Age", hint: "Time since the token's first pool.", value: o?.tokenCreatedAt === undefined ? NONE : formatTimeAgo(o.tokenCreatedAt * 1000, now) },
  ];
}
