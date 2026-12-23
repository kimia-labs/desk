import { IconPlayerPlayFilled } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { WidgetError } from "@/board/WidgetStates";
import { openExternal } from "@/lib/persist";
import { cn } from "@/lib/utils";
import { run, showRun, useBacktest, type Tab } from "../useBacktest";
import { DataTab } from "./DataTab";
import { EquityCard } from "./EquityCard";
import { Header } from "./Header";
import { HeatCard } from "./HeatCard";
import { StatusRows } from "./StatusRows";
import { StrategyPanel } from "./StrategyPanel";
import { TradesCard } from "./TradesCard";
import { TradesTab } from "./TradesTab";

/** Right column: the reference design (header, status rows, cards) + PyneSys credit. */
export function ResultsPane() {
  const tab = useBacktest((s) => s.tab);
  return (
    <section aria-label="Backtest results" className="flex min-h-0 min-w-0 flex-col overflow-hidden rounded-window bg-surface">
      <Header />
      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-3 pb-3">
        <StatusRows />
        <StrategyPanel />
        <Body tab={tab} />
      </div>
      <footer className="shrink-0 pb-2 text-center text-[11px] text-faint">
        Powered by{" "}
        <button type="button" onClick={() => void openExternal("https://pynesys.io")} className="underline-offset-2 outline-none hover:text-foreground hover:underline focus-visible:ring-2 focus-visible:ring-ring">
          PyneSys (https://pynesys.io)
        </button>
      </footer>
    </section>
  );
}

function Body({ tab }: { tab: Tab }) {
  const shown = useBacktest((s) => s.shown);
  const compare = useBacktest((s) => s.compare);
  const live = useBacktest((s) => !!s.live);
  if (!shown) return live ? null : <Empty />;
  if (shown.summary.status !== "done") return null; // status rows say why
  if (shown.error) return <WidgetError message={`Result unavailable: ${shown.error}`} onRetry={() => void showRun(shown.summary.id)} />;
  if (!shown.result) return <CardSkeletons />;
  return (
    // the previous result stays readable (dimmed) while a new run is going
    <div className={cn("flex flex-col gap-3 transition-opacity", live && "opacity-50")}>
      {tab === "overview" ? (
        <>
          <EquityCard result={shown.result} compare={compare?.result} />
          <HeatCard result={shown.result} />
          <TradesCard result={shown.result} />
        </>
      ) : tab === "trades" ? (
        <TradesTab spec={shown.summary.spec} result={shown.result} />
      ) : (
        <DataTab runId={shown.summary.id} />
      )}
    </div>
  );
}

function Empty() {
  const name = useBacktest((s) => s.name);
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 rounded-panel bg-panel p-8 text-center ring-1 ring-line">
      <p className="text-[14px] font-medium">No runs yet</p>
      <p className="max-w-xs text-[12px] text-muted-foreground">
        Run {name ? <b className="font-medium text-foreground">{name}</b> : "a strategy"} to see its equity, drawdowns and every trade here.
      </p>
      <Button onClick={() => void run()} disabled={!name}>
        <IconPlayerPlayFilled aria-hidden /> Run <span className="text-primary-foreground/70">⌘↵</span>
      </Button>
    </div>
  );
}

function CardSkeletons() {
  return (
    <div role="status" aria-label="Loading result" className="flex flex-col gap-3">
      {[260, 200].map((h) => (
        <Skeleton key={h} className="rounded-panel bg-panel" style={{ height: h }} />
      ))}
    </div>
  );
}
