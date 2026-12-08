import { formatPct } from "@/lib/format";
import { VENUE_LABEL, type Market } from "@/model";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { fundingBars, fundingDomain, type FundingPoint } from "./fundingBars";
import { useFundingHistory } from "./useFundingHistory";

const RATE_DECIMALS = 4;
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
  const { bars, zeroY } = fundingBars(points);
  const { min, max } = fundingDomain(points);
  return (
    <div className="flex h-full flex-col gap-1 p-3 text-[11px] text-muted-foreground">
      <span>Funding rate (hourly)</span>
      <div className="flex min-h-0 flex-1 gap-2">
        <svg
          role="img"
          aria-label={`Funding rate history, ${formatPct(min, RATE_DECIMALS)} to ${formatPct(max, RATE_DECIMALS)}`}
          viewBox="0 0 100 100"
          preserveAspectRatio="none"
          className="min-h-0 flex-1"
        >
          <line x1={0} x2={100} y1={zeroY} y2={zeroY} className="stroke-line" vectorEffect="non-scaling-stroke" />
          {bars.map((b) => (
            <rect key={b.time} x={b.x} y={b.y} width={b.width} height={b.height} className={b.rate < 0 ? "fill-neg" : "fill-pos"}>
              <title>{`${stamp.format(b.time)} · ${formatPct(b.rate, RATE_DECIMALS)}`}</title>
            </rect>
          ))}
        </svg>
        <div className="flex flex-col justify-between font-mono tabular-nums">
          <span>{formatPct(max, RATE_DECIMALS)}</span>
          <span>{formatPct(min, RATE_DECIMALS)}</span>
        </div>
      </div>
      <div className="flex justify-between font-mono tabular-nums">
        <span>{day.format(points[0].time)}</span>
        <span>{day.format(points[points.length - 1].time)}</span>
      </div>
    </div>
  );
}
