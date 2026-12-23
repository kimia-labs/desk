import { useState } from "react";
import { IconBolt, IconFlask } from "@tabler/icons-react";
import { BusyButton, StrategyRunRow } from "@/components/StrategyRunRow";
import { Button } from "@/components/ui/button";
import type { StrategyRun } from "@/gen";
import { isActive, startPaper, useStrategyPolling, useStrategyRuns } from "@/store/strategyRuns";
import { useBacktest } from "../useBacktest";
import { GoLiveDialog } from "./GoLiveDialog";

const PERP = /^(pacifica|phoenix):/;

/** Under a finished backtest: paper trade it, then take the paper run live. Also every active run. */
export function StrategyPanel() {
  useStrategyPolling();
  const runs = useStrategyRuns((s) => s.runs);
  const shown = useBacktest((s) => s.shown?.summary);
  const [goingLive, setGoingLive] = useState<StrategyRun | null>(null);
  // active ones always; of this backtest also the last one that ended, to read why
  const lastEnded = runs.find((r) => r.backtestId === shown?.id && !isActive(r));
  const listed = runs.filter((r) => isActive(r) || r === lastEnded);
  const isPapered = runs.some((r) => r.backtestId === shown?.id && r.mode === "paper" && isActive(r));
  const canPaper = shown?.status === "done" && !isPapered;
  if (!canPaper && listed.length === 0) return null;
  return (
    <section aria-label="Paper and live" className="flex flex-col gap-2">
      {canPaper && (
        <div className="flex items-center gap-3 rounded-panel bg-panel p-3 ring-1 ring-line">
          <p className="min-w-0 flex-1 text-[12px] text-muted-foreground">
            {shown.spec.markets.every((m) => PERP.test(m))
              ? "Run this strategy on live candles with a simulated account. No real orders. It decides once per closed bar."
              : "Paper trading works on Pacifica and Phoenix perps only."}
          </p>
          {shown.spec.markets.every((m) => PERP.test(m)) && <BusyButton label="Paper trade" icon={<IconFlask aria-hidden />} onClick={() => startPaper(shown.id)} />}
        </div>
      )}
      {listed.map((r) => (
        <StrategyRunRow key={r.id} run={r}>
          {r.mode === "paper" && (
            <>
              {r.liveNeeds && <span className="mr-auto text-[11px] text-faint">Live: {r.liveNeeds}</span>}
              <Button size="sm" variant="secondary" disabled={!!r.liveNeeds} onClick={() => setGoingLive(r)}>
                <IconBolt aria-hidden /> Go live
              </Button>
            </>
          )}
        </StrategyRunRow>
      ))}
      {goingLive && <GoLiveDialog key={goingLive.id} run={goingLive} onClose={() => setGoingLive(null)} />}
    </section>
  );
}
