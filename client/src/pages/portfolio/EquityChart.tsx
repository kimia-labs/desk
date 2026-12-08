import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import type { EquityPoint } from "@/gen";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useSettings } from "@/store/settings";
import { Panel } from "@/pages/portfolio/Panel";
import { EQUITY_RANGES, equityPaths, maskAmount, rangeStart, type EquityRange } from "@/pages/portfolio/portfolioMath";

const VIEW_W = 600;
const VIEW_H = 160;
const NO_HISTORY = "Equity history only covers time Desk was open. Keep it running to build the chart.";

export function EquityChart() {
  const [range, setRange] = useState<EquityRange>("7d");
  const history = useEquityHistory(range);
  return (
    <Panel title="Equity" className="min-h-64" aside={<RangeButtons value={range} onChange={setRange} />}>
      <div className="flex flex-1 flex-col p-4">
        {history.error ? (
          <WidgetError message={`Equity history unavailable: ${history.error}`} onRetry={history.reload} />
        ) : history.points ? (
          <EquityPlot points={history.points} />
        ) : (
          <WidgetLoading rows={5} />
        )}
      </div>
    </Panel>
  );
}

function useEquityHistory(range: EquityRange) {
  const [points, setPoints] = useState<EquityPoint[]>();
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  useEffect(() => {
    let isCurrent = true;
    const now = Date.now();
    setPoints(undefined);
    setError(undefined);
    source.equityHistory(rangeStart(range, now), now).then(
      (p) => isCurrent && setPoints(p),
      (e) => isCurrent && setError(toErrorDto(e).message),
    );
    return () => {
      isCurrent = false;
    };
  }, [range, attempt]);
  return { points, error, reload };
}

function RangeButtons({ value, onChange }: { value: EquityRange; onChange: (r: EquityRange) => void }) {
  return EQUITY_RANGES.map((r) => (
    <Button
      key={r}
      size="xs"
      variant={r === value ? "secondary" : "ghost"}
      aria-pressed={r === value}
      onClick={() => onChange(r)}
    >
      {r}
    </Button>
  ));
}

function EquityPlot({ points }: { points: EquityPoint[] }) {
  const hidden = useSettings((s) => s.hideBalances);
  const paths = equityPaths(points, VIEW_W, VIEW_H);
  if (!paths) return <p className="m-auto max-w-sm text-center text-[12px] text-muted-foreground">{NO_HISTORY}</p>;

  const first = points[0];
  const last = points[points.length - 1];
  const change = last.totalEquityUsd - first.totalEquityUsd;
  return (
    <div className="flex flex-1 flex-col gap-2 text-[11px] text-muted-foreground">
      <div className="flex justify-between font-mono tabular-nums">
        <span>High {maskAmount(formatUsd(paths.max), hidden)}</span>
        <span className={cn(change >= 0 ? "text-pos" : "text-neg")}>{maskAmount(formatSignedUsd(change), hidden)} over range</span>
      </div>
      <svg
        role="img"
        aria-label="Total equity over time"
        viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
        preserveAspectRatio="none"
        className="h-40 w-full flex-1 text-up"
      >
        <path d={paths.area} className="fill-current opacity-15" />
        <path d={paths.line} fill="none" stroke="currentColor" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
      </svg>
      <div className="flex justify-between font-mono tabular-nums">
        <span>Low {maskAmount(formatUsd(paths.min), hidden)}</span>
        <span>
          {formatTime(first.time)} – {formatTime(last.time)}
        </span>
      </div>
    </div>
  );
}

const formatTime = (ms: number) => new Date(ms).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
