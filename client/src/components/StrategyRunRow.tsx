import { useState } from "react";
import { IconPlayerPlayFilled, IconPlayerStopFilled } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import type { StrategyRun } from "@/gen";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { resumeStrategy, stopStrategy } from "@/store/strategyRuns";

export const marketOf = (r: StrategyRun) => {
  const [venue, symbol] = r.spec.markets[0].split(":");
  return `${symbol} on ${VENUE_LABEL[venue as Venue] ?? venue}`;
};

/** "Long 2.5", "Short 1" or "Flat" for a signed size. */
export const sideText = (size: number) => (size === 0 ? "Flat" : `${size > 0 ? "Long" : "Short"} ${formatNumber(Math.abs(size), 4).replace(/\.?0+$/, "")}`);

const STATUS_TEXT = { running: "text-pos", paused: "text-warn", stopped: "text-faint" } as const;

/** One paper or live run: what it is, how it does, why it waits, and Stop. */
export function StrategyRunRow({ run, children }: { run: StrategyRun; children?: React.ReactNode }) {
  const isLive = run.mode === "live";
  const facts = [
    ["Equity", formatUsd(run.equity)],
    ["Trades", String(run.closedTrades)],
    ["Position", sideText(run.position)],
    ["Last signal", run.bars === 0 ? "Waiting for a bar" : sideText(run.target)],
  ];
  return (
    <article aria-label={`${isLive ? "Live" : "Paper"} ${run.spec.strategy}`} className={cn("flex flex-col gap-2 rounded-panel bg-panel p-3 ring-1", isLive && run.status !== "stopped" ? "ring-warn/50" : "ring-line")}>
      <header className="flex items-center gap-2">
        <span className={cn("rounded-full px-2 py-0.5 text-[11px] font-semibold", isLive ? "bg-warn/15 text-warn" : "bg-panel-2 text-muted-foreground")}>{isLive ? "LIVE" : "Paper"}</span>
        <div className="min-w-0 flex-1">
          <p className="truncate text-[13px] font-medium">{run.spec.strategy}</p>
          <p className="truncate text-[11px] text-faint">
            {marketOf(run)} · {run.spec.interval} · <span className={STATUS_TEXT[run.status]}>{run.status[0].toUpperCase() + run.status.slice(1)}</span>
          </p>
        </div>
        <b className={cn("tabular-nums text-[13px] font-medium", run.pnl >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(run.pnl)}</b>
      </header>
      <dl className="grid grid-cols-4 gap-2 text-[11px]">
        {facts.map(([label, value]) => (
          <div key={label} className="min-w-0">
            <dt className="text-faint">{label}</dt>
            <dd className="truncate tabular-nums">{value}</dd>
          </div>
        ))}
      </dl>
      {run.message && (
        <p role="status" className={cn("text-[12px]", run.status === "paused" ? "text-warn" : "text-muted-foreground")}>
          {run.message}
        </p>
      )}
      {run.status !== "stopped" && (
        <div className="flex items-center justify-end gap-2">
          {children}
          {run.status === "paused" && <BusyButton label="Resume" icon={<IconPlayerPlayFilled aria-hidden />} onClick={() => resumeStrategy(run)} />}
          <BusyButton label="Stop" icon={<IconPlayerStopFilled aria-hidden />} onClick={() => stopStrategy(run.id)} />
        </div>
      )}
    </article>
  );
}

/** Disabled while its action runs: stopping can wait a few seconds for an order in flight. */
export function BusyButton({ label, icon, onClick }: { label: string; icon: React.ReactNode; onClick: () => Promise<unknown> }) {
  const [isBusy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    await onClick();
    setBusy(false);
  };
  return (
    <Button size="sm" variant="secondary" disabled={isBusy} onClick={() => void run()}>
      {icon} {label}
    </Button>
  );
}
