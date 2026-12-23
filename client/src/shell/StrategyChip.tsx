import { IconRobot } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { StrategyRunRow } from "@/components/StrategyRunRow";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { formatSignedUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { activeLive, isActive, useStrategyPolling, useStrategyRuns } from "@/store/strategyRuns";

/** Shown while any strategy runs or waits, so a live one is never hidden. Live goes before paper. */
export function StrategyChip() {
  useStrategyPolling();
  const runs = useStrategyRuns((s) => s.runs).filter(isActive);
  if (runs.length === 0) return null;
  const live = activeLive(runs);
  const shown = live.length > 0 ? live : runs;
  const isPaused = shown.some((r) => r.status === "paused");
  const label = `${live.length > 0 ? "Live" : "Paper"} ${shown.length}${isPaused ? " paused" : ""}`;
  const pnl = shown.reduce((sum, r) => sum + r.pnl, 0);
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="sm" aria-label={`Strategies: ${label}`} className={cn("h-8 gap-1.5 px-2 text-[13px]", live.length > 0 || isPaused ? "text-warn" : "text-muted-foreground")}>
          <IconRobot aria-hidden className="h-4 w-4" />
          {label}
          <span className={cn("tabular-nums", pnl >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(pnl)}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="flex max-h-[70vh] w-[400px] flex-col gap-2 overflow-y-auto p-2">
        {[...live, ...runs.filter((r) => r.mode === "paper")].map((r) => (
          <StrategyRunRow key={r.id} run={r} />
        ))}
        <p className="px-1 text-[11px] text-faint">Strategies only run while Desk is open. Stopping one leaves its position open.</p>
      </PopoverContent>
    </Popover>
  );
}
