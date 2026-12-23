import { useState } from "react";
import { Button } from "@/components/ui/button";
import type { VenueTwap } from "@/gen";
import { formatNumber } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { cancelVenueTwap, twapName, twapProgress, twapTimeLeft } from "@/lib/venueTwaps";
import { VENUE_LABEL } from "@/model";

const DECIMALS = 4;

/** TWAPs the venue runs itself, with progress and a Cancel. */
export function VenueTwapRow({ twap: t }: { twap: VenueTwap }) {
  const now = useNow();
  const [isBusy, setBusy] = useState(false);
  const progress = twapProgress(t);
  const cancel = async () => {
    setBusy(true);
    await cancelVenueTwap(t).finally(() => setBusy(false));
  };
  return (
    <li className="flex flex-col gap-1.5 rounded-control bg-background/40 p-3">
      <div className="flex items-baseline justify-between gap-2">
        <span className="min-w-0 truncate font-semibold">{twapName(t)}</span>
        <span className="shrink-0 text-pos">Running</span>
      </div>
      <div role="progressbar" aria-label={`${twapName(t)} filled`} aria-valuenow={Math.round(progress)} aria-valuemin={0} aria-valuemax={100} className="h-1.5 overflow-hidden rounded-full bg-panel-2">
        <div className={cn("h-full", t.side === "buy" ? "bg-pos" : "bg-neg")} style={{ width: `${progress}%` }} />
      </div>
      <div className="flex flex-wrap justify-between gap-x-3 tabular-nums text-[11px] text-muted-foreground">
        <span>
          {formatNumber(t.filled, DECIMALS)} / {formatNumber(t.size, DECIMALS)}
        </span>
        <span>avg {t.avgPrice ? formatNumber(t.avgPrice, DECIMALS) : "—"}</span>
        <span>{twapTimeLeft(t, now)}</span>
      </div>
      <p className="text-[11px] text-muted-foreground">
        Run by {VENUE_LABEL[t.venue]}: goes on when Desk is closed or locked.{t.reduceOnly && " Reduce only."}
      </p>
      <div className="flex justify-end">
        <Button size="xs" variant="secondary" disabled={isBusy} onClick={() => void cancel()}>
          Cancel
        </Button>
      </div>
    </li>
  );
}
