import { IconSparkles } from "@tabler/icons-react";
import type { BacktestResult } from "@/gen";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { OUTCOMES, dotGrid, insight, outcomeCounts, type Outcome } from "../math";
import { setDraft, setTab } from "../useBacktest";
import { Card } from "./Card";
import { COMPOSER_ID } from "./Composer";

const LABEL: Record<Outcome, string> = { win: "Wins", loss: "Losses", liquidated: "Liquidated", open: "Open" };
const DOT: Record<Outcome, string> = { win: "bg-pos", loss: "bg-neg", liquidated: "bg-warn", open: "bg-neutral-500" };
/** dots per column before the grid gets taller */
const COLS = 36;
const MIN_ROWS = 5;

/** "Trades 53 by outcome": one dot per trade (wins / losses / liquidated / open), a computed fact, actions. */
export function TradesCard({ result }: { result: BacktestResult }) {
  const counts = outcomeCounts(result.trades);
  const { per, dots } = dotGrid(counts);
  const rows = dots.length <= COLS ? 1 : Math.max(MIN_ROWS, Math.ceil(dots.length / COLS));
  const fact = insight(result.trades, result.stats);
  const total = result.trades.length;

  return (
    <Card
      title={
        <>
          Trades <span className="text-faint">{formatNumber(total, 0)}</span> by outcome
        </>
      }
      caption={per === 1 ? "1 dot = 1 trade" : `1 dot = ${per} trades`}
    >
      {total > 0 && (
        <div
          role="img"
          aria-label={OUTCOMES.filter((o) => counts[o]).map((o) => `${LABEL[o]} ${counts[o]}`).join(", ")}
          className="grid w-fit gap-1"
          style={{ gridTemplateRows: `repeat(${rows}, 10px)`, gridAutoFlow: "column", gridAutoColumns: "10px" }}
        >
          {dots.map((o, i) => (
            <span key={i} className={cn("size-2.5 rounded-full", DOT[o])} />
          ))}
        </div>
      )}
      <ul className="flex flex-wrap gap-x-5 gap-y-1 text-[13px] text-muted-foreground">
        {OUTCOMES.filter((o) => counts[o] > 0 || o === "win" || o === "loss").map((o) => (
          <li key={o} className="flex items-center gap-2">
            <span className={cn("size-2 rounded-full", DOT[o])} aria-hidden />
            {LABEL[o]} <b className="font-mono font-medium text-foreground">{counts[o]}</b>
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap items-center gap-2 pt-1">
        <p className="flex min-w-0 flex-1 basis-56 items-center gap-2 text-[13px] text-muted-foreground">
          <IconSparkles className="size-4 shrink-0 text-primary" aria-hidden />
          <span>{fact ?? `${formatNumber(total, 0)} trades`}</span>
        </p>
        <button
          type="button"
          onClick={() => setTab("trades")}
          className="h-9 rounded-full bg-panel px-4 text-[13px] font-medium ring-1 ring-line outline-none hover:bg-panel-2 focus-visible:ring-2 focus-visible:ring-ring"
        >
          Show trades
        </button>
        <button
          type="button"
          onClick={() => {
            setDraft(fact ? `${fact}. Why?` : "Why did this strategy trade the way it did?");
            document.getElementById(COMPOSER_ID)?.focus();
          }}
          className="h-9 rounded-full bg-neutral-200 px-4 text-[13px] font-medium text-neutral-900 outline-none hover:bg-white focus-visible:ring-2 focus-visible:ring-ring"
        >
          Ask why
        </button>
      </div>
    </Card>
  );
}
