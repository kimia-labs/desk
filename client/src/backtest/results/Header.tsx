import { useState } from "react";
import { IconHistory } from "@tabler/icons-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { RunSummary } from "@/gen";
import { formatSignedUsd, formatTimeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { specSubtitle } from "../math";
import { MarketLogo } from "../MarketLogo";
import { Pills } from "../Pills";
import { compareWith, setTab, showRun, useBacktest, type Tab } from "../useBacktest";

const TABS = [
  { value: "overview", label: "Overview" },
  { value: "trades", label: "Trades" },
  { value: "data", label: "Data" },
] as const;

/** History button · strategy + subtitle · Overview / Trades. */
export function Header() {
  const shown = useBacktest((s) => s.shown?.summary);
  const name = useBacktest((s) => s.name);
  const tab = useBacktest((s) => s.tab);
  return (
    <header className="flex shrink-0 items-center gap-3 p-3">
      <History />
      <div className="min-w-0 flex-1">
        <h2 className="truncate text-[15px] font-medium">{shown?.spec.strategy ?? name ?? "Backtest"}</h2>
        <p className="flex items-center gap-1.5 text-[12px] text-faint">
          {shown?.spec.markets[0] && <MarketLogo id={shown.spec.markets[0]} withVenue />}
          <span className="truncate">{shown ? specSubtitle(shown.spec) : "No runs yet"}</span>
        </p>
      </div>
      <Pills label="View" value={tab} options={TABS} onChange={(t: Tab) => setTab(t)} />
    </header>
  );
}

const STATUS_DOT: Record<RunSummary["status"], string> = {
  done: "bg-pos",
  failed: "bg-neg",
  cancelled: "bg-neutral-500",
  timed_out: "bg-warn",
};

/** Past runs: open one, or compare it with the one shown. */
function History() {
  const [open, setOpen] = useState(false);
  const runs = useBacktest((s) => s.runs) ?? [];
  const shownId = useBacktest((s) => s.shown?.summary.id);
  const compareId = useBacktest((s) => s.compare?.summary.id);
  const shownDone = useBacktest((s) => s.shown?.summary.status === "done");
  const now = Date.now();
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label="Run history"
          className="grid size-10 shrink-0 place-items-center rounded-full bg-panel text-muted-foreground ring-1 ring-line outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        >
          <IconHistory className="size-[18px]" aria-hidden />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[380px] p-1.5">
        <h3 className="px-2 pt-1 pb-2 text-[12px] font-medium">Past runs</h3>
        {runs.length === 0 ? (
          <p className="px-2 pb-2 text-[12px] text-muted-foreground">No runs yet.</p>
        ) : (
          <ul className="flex max-h-96 flex-col overflow-y-auto">
            {runs.map((r) => {
              const pnl = r.stats?.netPnl;
              const canCompare = shownDone && r.status === "done" && r.id !== shownId;
              return (
                <li key={r.id} className={cn("flex items-center gap-1 rounded-control", r.id === shownId && "bg-panel-2")}>
                  <button
                    type="button"
                    onClick={() => {
                      void showRun(r.id);
                      setOpen(false);
                    }}
                    className="flex min-w-0 flex-1 items-center gap-2 rounded-control px-2 py-1.5 text-left outline-none hover:bg-panel-2 focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    <span className={cn("size-2 shrink-0 rounded-full", STATUS_DOT[r.status])} aria-label={r.status.replace("_", " ")} />
                    {r.spec.markets[0] && <MarketLogo id={r.spec.markets[0]} size={18} withVenue />}
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[12px]">{r.spec.strategy}</span>
                      <span className="block truncate text-[11px] text-faint">
                        {specSubtitle(r.spec)} · {formatTimeAgo(r.createdAt, now)} ago
                      </span>
                    </span>
                    <span className={cn("shrink-0 tabular-nums text-[12px]", pnl === undefined ? "text-faint" : pnl >= 0 ? "text-pos" : "text-neg")}>
                      {pnl === undefined ? r.status.replace("_", " ") : formatSignedUsd(pnl, 0)}
                    </span>
                  </button>
                  {canCompare && (
                    <button
                      type="button"
                      aria-pressed={compareId === r.id}
                      onClick={() => void compareWith(r.id)}
                      className={cn(
                        "mr-1 shrink-0 rounded-full px-2 py-0.5 text-[11px] ring-1 outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        compareId === r.id ? "bg-primary/15 text-primary ring-primary/40" : "text-faint ring-line hover:text-foreground",
                      )}
                    >
                      Compare
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </PopoverContent>
    </Popover>
  );
}
