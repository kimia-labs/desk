import { source } from "@/data/source";
import { usePoll } from "@/lib/usePoll";
import { checks, counts } from "./safety";

/** Safety moves slowly; one check is 4 credits. */
export const SAFETY_POLL_MS = 300_000;

export function SafetyCounts({ red, warn }: { red: number; warn: number }) {
  return (
    <span className="inline-flex items-center gap-1.5 font-mono text-[11px] tabular-nums" aria-label={`Safety: ${red} red, ${warn} warn`}>
      <span className={red ? "text-neg" : "text-muted-foreground"}>{red} red</span>
      <span className={warn ? "text-warn" : "text-muted-foreground"}>{warn} warn</span>
    </span>
  );
}

/** Red/warn check counts for a spot token, shown next to its name. */
export function SafetyBadge({ mint }: { mint: string }) {
  const { data } = usePoll(() => source.tokenSafety(mint), SAFETY_POLL_MS, [mint]);
  return data ? <SafetyCounts {...counts(checks(data))} /> : null;
}
