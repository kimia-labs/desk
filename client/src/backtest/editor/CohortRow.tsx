import { useEffect, useState } from "react";
import { Input } from "@/components/ui/input";
import { NumericInput } from "@/components/ui/numeric-input";
import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { COHORT_MAX_CREDITS, HORIZONS, HORIZON_S, MAX_COHORT_POOLS, cohortCredits, cohortWindow, shortDate, type Horizon } from "../math";
import { Pills } from "../Pills";
import { setCohort, useBacktest } from "../useBacktest";

type Preview = { pools: number; since: number } | { error: string } | null;
const HORIZON_OPTIONS = HORIZONS.map((h) => ({ value: h, label: h }));
const today = () => new Date().toISOString().slice(0, 10);

/** Cohort pick: recorded launches between two dates, each run for the horizon from its launch. */
export function CohortRow() {
  const cohort = useBacktest((s) => s.cohort);
  const interval = useBacktest((s) => s.form.interval);
  const [preview, setPreview] = useState<Preview>(null);

  useEffect(() => {
    const window = cohortWindow({ from: cohort.from, to: cohort.to, horizon: "1d", maxPools: "1" });
    if (typeof window === "string") {
      setPreview(null);
      return;
    }
    let alive = true;
    source.cohort(window.from, window.to).then(
      (c) => alive && setPreview({ pools: c.pools.length, since: c.recordedSince }),
      (e) => alive && setPreview({ error: toErrorDto(e).message }),
    );
    return () => {
      alive = false;
    };
  }, [cohort.from, cohort.to]);

  const pools = preview && "pools" in preview ? Math.min(preview.pools, Number(cohort.maxPools) || 0) : 0;
  const credits = cohortCredits(pools, { horizonSecs: HORIZON_S[cohort.horizon], interval });
  return (
    <>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-[11px] text-faint">
        <span className="w-16 shrink-0">Launched</span>
        <div className="flex items-center gap-1">
          <Input type="date" aria-label="Launched from (UTC)" max={cohort.to || today()} value={cohort.from} onChange={(e) => setCohort({ from: e.target.value })} className="h-7 w-32 text-[12px]" />
          –
          <Input type="date" aria-label="Launched to (UTC)" min={cohort.from} max={today()} value={cohort.to} onChange={(e) => setCohort({ to: e.target.value })} className="h-7 w-32 text-[12px]" />
        </div>
        <Pills label="Horizon" size="sm" value={cohort.horizon} options={HORIZON_OPTIONS} onChange={(horizon: Horizon) => setCohort({ horizon })} />
        <label className="flex items-center gap-1.5">
          Max pools
          <div className="w-14">
            <NumericInput value={cohort.maxPools} onChange={(maxPools) => setCohort({ maxPools })} decimals={0} min={1} max={MAX_COHORT_POOLS} className="h-7 text-[12px]" />
          </div>
        </label>
      </div>
      <p className={cn("-mt-1 pl-[70px] text-[11px] text-faint", preview && "error" in preview && "text-neg")}>
        {!preview
          ? "Recorded launches only: no survivor bias"
          : "error" in preview
            ? preview.error
            : `Recorded since ${shortDate(preview.since)} · ${preview.pools} launches · ~${formatNumber(credits, 0)} credits${credits > COHORT_MAX_CREDITS ? ` (max ${formatNumber(COHORT_MAX_CREDITS, 0)})` : ""}`}
      </p>
    </>
  );
}
