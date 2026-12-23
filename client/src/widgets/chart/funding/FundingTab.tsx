import { useState, type PointerEvent } from "react";
import { formatPct } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Market } from "@/model";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { fundingBars, fundingDomain, fundingTicks, type FundingPoint } from "./fundingBars";
import { useFundingHistory } from "./useFundingHistory";

const RATE_DECIMALS = 4;
const HOURS_PER_YEAR = 24 * 365;
const day = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" });
const stamp = new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "short", hour12: false });

export function FundingTab({ market }: { market: Market }) {
  const state = useFundingHistory(market);
  if (state.status === "loading") return <WidgetLoading />;
  if (state.status === "unavailable") return <WidgetEmpty message={`Not available for ${VENUE_LABEL[market.venue]}.`} />;
  if (state.status === "error") return <WidgetEmpty message={state.message} />;
  if (!state.points.length) return <WidgetEmpty message="No funding history yet." />;
  return <FundingChart points={state.points} />;
}

function FundingChart({ points }: { points: FundingPoint[] }) {
  const [hovered, setHovered] = useState<number | null>(null);
  const { bars, zeroY } = fundingBars(points);
  const { min, max } = fundingDomain(points);
  const shown = (hovered !== null && points[hovered]) || points[points.length - 1];
  const average = points.reduce((sum, p) => sum + p.rate, 0) / points.length;
  const onMove = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    setHovered(Math.min(points.length - 1, Math.max(0, Math.floor(((e.clientX - box.left) / box.width) * points.length))));
  };
  return (
    <div className="flex h-full flex-col gap-3 p-3 text-[11px] text-muted-foreground">
      <dl className="flex flex-wrap gap-x-6 gap-y-1 tabular-nums">
        <Stat label={hovered === null ? "Latest, hourly" : stamp.format(shown.time)} value={formatPct(shown.rate, RATE_DECIMALS)} rate={shown.rate} />
        <Stat label="Yearly (APR)" value={formatPct(shown.rate * HOURS_PER_YEAR)} rate={shown.rate} />
        <Stat label="Average APR, 7 days" value={formatPct(average * HOURS_PER_YEAR)} rate={average} />
        <Stat label="Who pays" value={shown.rate === 0 ? "Nobody" : shown.rate > 0 ? "Longs pay shorts" : "Shorts pay longs"} />
      </dl>
      <div className="flex min-h-0 flex-1 gap-2">
        <div className="relative min-w-0 flex-1" onPointerMove={onMove} onPointerLeave={() => setHovered(null)}>
          <svg
            role="img"
            aria-label={`Funding rate history, ${formatPct(min, RATE_DECIMALS)} to ${formatPct(max, RATE_DECIMALS)}`}
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            className="absolute inset-0 h-full w-full"
          >
            {fundingTicks(points).map((tick) => (
              <line key={tick.rate} x1={0} x2={100} y1={tick.y} y2={tick.y} className="stroke-line" vectorEffect="non-scaling-stroke" />
            ))}
            {bars.map((b, i) => (
              <rect key={b.time} x={b.x} y={b.y} width={b.width} height={b.height} className={b.rate < 0 ? "fill-neg" : "fill-pos"} opacity={i === hovered ? 1 : 0.55} />
            ))}
            <line x1={0} x2={100} y1={zeroY} y2={zeroY} className="stroke-muted-foreground" vectorEffect="non-scaling-stroke" />
          </svg>
        </div>
        <div className="relative w-14 shrink-0 tabular-nums">
          {fundingTicks(points).map((tick) => (
            <span key={tick.rate} className="absolute right-0 -translate-y-1/2" style={{ top: `${tick.y}%` }}>
              {tick.rate === 0 ? "0%" : formatPct(tick.rate, RATE_DECIMALS)}
            </span>
          ))}
        </div>
      </div>
      <div className="flex justify-between pr-16 tabular-nums">
        {[0, 1, 2, 3].map((i) => (
          <span key={i}>{day.format(points[Math.round((i / 3) * (points.length - 1))].time)}</span>
        ))}
      </div>
    </div>
  );
}

function Stat({ label, value, rate = 0 }: { label: string; value: string; rate?: number }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd className={cn("text-[13px] font-medium", rate > 0 ? "text-pos" : rate < 0 ? "text-neg" : "text-foreground")}>{value}</dd>
    </div>
  );
}
