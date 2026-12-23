import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import type { EquityPoint, VenueFlows } from "@/gen";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { equityChange } from "@/lib/portfolio";
import { VENUE_LABEL } from "@/model";
import { useAccount } from "@/store/account";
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
          <EquityPlot points={history.points} flows={history.flows} />
        ) : (
          <WidgetLoading rows={5} />
        )}
      </div>
    </Panel>
  );
}

function useEquityHistory(range: EquityRange) {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const [points, setPoints] = useState<EquityPoint[]>();
  /** undefined while loading; [] = no venue could be asked */
  const [flows, setFlows] = useState<VenueFlows[]>();
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  useEffect(() => {
    let isCurrent = true;
    const now = Date.now();
    setPoints(undefined);
    setFlows(undefined);
    setError(undefined);
    source.equityHistory(rangeStart(range, now), now).then(
      (p) => {
        if (!isCurrent) return;
        setPoints(p);
        if (p.length < 2) return;
        // carried values in the first point can be older than it
        const since = Math.min(...p[0].venues.map((v) => v.at), p[0].time);
        source.venueFlows(since).then(
          (f) => isCurrent && setFlows(f),
          () => isCurrent && setFlows([]),
        );
      },
      (e) => isCurrent && setError(toErrorDto(e).message),
    );
    return () => {
      isCurrent = false;
    };
  }, [range, attempt, pubkey]);
  return { points, flows, error, reload };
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

function EquityPlot({ points, flows }: { points: EquityPoint[]; flows?: VenueFlows[] }) {
  const hidden = useSettings((s) => s.hideBalances);
  const paths = equityPaths(points, VIEW_W, VIEW_H);
  if (!paths) return <p className="m-auto max-w-sm text-center text-[12px] text-muted-foreground">{NO_HISTORY}</p>;

  const first = points[0];
  const last = points[points.length - 1];
  const change = flows && equityChange(points, flows);
  // nothing could be told apart from a deposit: no number at all
  const isKnown = change && points.some((p) => p.venues.some((v) => v.venue !== "jupiter_predict" && !change.unknown.includes(v.venue)));
  const notes = [
    change && change.unknown.length > 0 && `Deposits and withdrawals unknown, not counted as PnL: ${change.unknown.map((v) => VENUE_LABEL[v]).join(", ")}`,
    points.some((p) => p.venues.some((v) => v.venue === "jupiter_predict")) && "Predictions are in the line, not in the PnL",
    paths.gaps > 0 && "Dashed: Desk was closed, nothing recorded",
  ].filter(Boolean);
  return (
    <div className="flex flex-1 flex-col gap-2 text-[11px] text-muted-foreground">
      <div className="flex justify-between tabular-nums">
        <span>High {maskAmount(formatUsd(paths.max), hidden)}</span>
        <span>
          {change && Math.abs(change.moved) >= 0.01 && `${change.moved > 0 ? "Deposited" : "Withdrawn"} ${maskAmount(formatUsd(Math.abs(change.moved)), hidden)} · `}
          PnL {isKnown ? <span className={change.pnl >= 0 ? "text-pos" : "text-neg"}>{maskAmount(formatSignedUsd(change.pnl), hidden)}</span> : "—"}
        </span>
      </div>
      <svg
        role="img"
        aria-label="Total equity over time"
        viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
        preserveAspectRatio="none"
        className="h-40 w-full flex-1 text-up"
      >
        <linearGradient id="equity-fill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="currentColor" stopOpacity={0.2} />
          <stop offset="1" stopColor="currentColor" stopOpacity={0} />
        </linearGradient>
        <path d={paths.area} fill="url(#equity-fill)" />
        <path d={paths.bridge} fill="none" stroke="currentColor" strokeWidth={1.5} strokeDasharray="4 4" className="opacity-40" vectorEffect="non-scaling-stroke" />
        <path d={paths.line} fill="none" stroke="currentColor" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
      </svg>
      <div className="flex justify-between tabular-nums">
        <span>Low {maskAmount(formatUsd(paths.min), hidden)}</span>
        <span>
          {formatTime(first.time)} – {formatTime(last.time)}
        </span>
      </div>
      {notes.length > 0 && <p>{notes.join(". ")}.</p>}
    </div>
  );
}

const formatTime = (ms: number) => new Date(ms).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
