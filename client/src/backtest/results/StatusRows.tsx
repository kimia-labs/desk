import type { ReactNode } from "react";
import { IconCheck, IconClock, IconExclamationMark, IconLoader2, IconPlayerStopFilled, IconUsersGroup, IconX } from "@tabler/icons-react";
import type { CohortSummary } from "@/gen";
import { Button } from "@/components/ui/button";
import { formatNumber, formatPct, formatSignedUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { barCount, biggest, drawdowns, marketShort, shortDate, specSubtitle } from "../math";
import { cancel, compareWith, jumpTo, useBacktest, type LiveRun, type Shown } from "../useBacktest";

type Tone = "pos" | "warn" | "neg" | "muted";
const BADGE: Record<Tone, string> = {
  pos: "bg-pos/15 text-pos",
  warn: "bg-warn/15 text-warn",
  neg: "bg-neg/15 text-neg",
  muted: "bg-panel-2 text-muted-foreground",
};

function Row({ tone, icon, children, aside }: { tone: Tone; icon: ReactNode; children: ReactNode; aside?: ReactNode }) {
  return (
    <li className="flex min-h-10 items-center gap-3">
      <span className={cn("grid size-8 shrink-0 place-items-center rounded-full [&_svg]:size-4", BADGE[tone])} aria-hidden>
        {icon}
      </span>
      <div className="min-w-0 flex-1 text-[14px] text-muted-foreground [&_b]:font-medium [&_b]:text-foreground">{children}</div>
      {aside}
    </li>
  );
}

/** Reference status rows: what ran, then the one thing to look at. Live progress while running. */
export function StatusRows() {
  const live = useBacktest((s) => s.live);
  const shown = useBacktest((s) => s.shown);
  const compare = useBacktest((s) => s.compare);
  const cohort = useBacktest((s) => (s.mode === "cohort" ? s.cohortResult : null));
  return (
    <ul aria-live="polite" className="flex flex-col gap-1 px-1">
      {!live && cohort && <CohortRow summary={cohort} />}
      {live ? <LiveRows live={live} /> : shown ? <ShownRows shown={shown} /> : null}
      {!live && compare && (
        <Row tone="muted" icon={<span className="h-0 w-3.5 border-t-2 border-dashed border-primary" />} aside={<ClearCompare />}>
          vs <b>{compare.summary.spec.strategy}</b> {specSubtitle(compare.summary.spec)}
          {compare.summary.stats && <Pnl value={compare.summary.stats.netPnl} />}
        </Row>
      )}
    </ul>
  );
}

const Pnl = ({ value }: { value: number }) => <b className={cn("ml-1 tabular-nums", value >= 0 ? "text-pos!" : "text-neg!")}>{formatSignedUsd(value, 0)}</b>;

function ClearCompare() {
  return (
    <Button size="icon-xs" variant="ghost" aria-label="Stop comparing" onClick={() => void compareWith(null)}>
      <IconX aria-hidden />
    </Button>
  );
}

function LiveRows({ live }: { live: LiveRun }) {
  const now = useNow(250);
  const stop = (
    <Button size="sm" variant="secondary" onClick={() => void cancel()} disabled={!live.id}>
      <IconPlayerStopFilled aria-hidden /> Cancel
    </Button>
  );
  const spin = <IconLoader2 className="animate-spin" />;
  switch (live.stage) {
    case "starting":
      return (
        <Row tone="muted" icon={spin} aside={stop}>
          Starting…
        </Row>
      );
    case "fetching":
      return (
        <Row tone="muted" icon={spin} aside={stop}>
          Fetching <b>{marketShort(live.market ?? "")}</b> data{" "}
          <span className="tabular-nums">
            {live.done}/{live.total}
          </span>
          <Progress value={(live.done ?? 0) / (live.total || 1)} />
        </Row>
      );
    case "waiting":
      return (
        <Row tone="warn" icon={<IconClock />} aside={stop}>
          Venue rate limit, retrying in <b className="tabular-nums">{Math.max(0, Math.ceil(((live.waitUntil ?? now) - now) / 1000))}s</b>
        </Row>
      );
    case "cohort":
      return (
        <Row tone="muted" icon={spin} aside={stop}>
          Cohort runs{" "}
          <span className="tabular-nums">
            {live.done}/{live.total}
          </span>
          <Progress value={live.progress} />
        </Row>
      );
    case "running":
      return (
        <Row tone="muted" icon={spin} aside={stop}>
          Running strategy <b className="tabular-nums">{Math.round(live.progress * 100)}%</b>
          <Progress value={live.progress} />
        </Row>
      );
  }
}

const pctOr = (f?: number) => (f === undefined ? "–" : formatPct(f, 1));

/** Cohort outcome; each child run is in the run list. */
function CohortRow({ summary: c }: { summary: CohortSummary }) {
  return (
    <Row tone="muted" icon={<IconUsersGroup />}>
      Cohort ran <b>{c.done}/{c.total}</b> launches · hit <b className="tabular-nums">{c.hitRate === undefined ? "–" : `${Math.round(c.hitRate * 100)}%`}</b> · median{" "}
      <b className="tabular-nums">{pctOr(c.medianReturn)}</b> · mean <b className="tabular-nums">{pctOr(c.meanReturn)}</b> · died{" "}
      <b className="tabular-nums">{c.diedPct === undefined ? "–" : `${Math.round(c.diedPct * 100)}%`}</b>
      <p className="text-[12px] text-faint">~{formatNumber(c.estCredits, 0)} credits</p>
    </Row>
  );
}

function Progress({ value }: { value: number }) {
  return (
    <div role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value * 100)} className="mt-1.5 h-1 overflow-hidden rounded-full bg-panel-2">
      <div className="h-full rounded-full bg-primary transition-[width] duration-200" style={{ width: `${value * 100}%` }} />
    </div>
  );
}

function ShownRows({ shown }: { shown: Shown }) {
  const { summary, result } = shown;
  switch (summary.status) {
    case "cancelled":
      return (
        <Row tone="muted" icon={<IconX />}>
          Cancelled
        </Row>
      );
    case "timed_out":
      return (
        <Row tone="warn" icon={<IconClock />}>
          Timed out after <b>10 minutes</b>
        </Row>
      );
    case "failed":
      return <FailedRows summary={summary} />;
    case "done": {
      const net = summary.stats?.netPnl ?? 0;
      const dd = result ? biggest(drawdowns(result.equity)) : undefined;
      return (
        <>
          <Row tone="pos" icon={<IconCheck />}>
            Ran <b>{formatNumber(barCount(summary.spec), 0)} bars</b> to <Pnl value={net} />
            {summary.stats && <span className="ml-1.5 tabular-nums text-[12px] text-faint">{formatPct(summary.stats.returnPct, 1)}</span>}
          </Row>
          {dd && result && dd.depth > 0 && (
            <Row tone="warn" icon={<IconExclamationMark />}>
              Biggest drawdown{" "}
              <b>
                {shortDate(result.equity[dd.start].time)} → {shortDate(result.equity[dd.trough].time)}
              </b>
              <span className="ml-2 tabular-nums text-neg">{formatPct(-dd.depth, 1)}</span>
            </Row>
          )}
        </>
      );
    }
  }
}

/** "NameError on line 8" (jumps to the line) + the traceback. */
function FailedRows({ summary }: { summary: Shown["summary"] }) {
  const error = summary.error;
  const kind = error?.message.match(/^(\w+(?:Error|Exception|Interrupt))\b/)?.[1];
  const line = error?.line;
  return (
    <>
      <Row tone="neg" icon={<IconX />}>
        <b>{kind ?? "Run failed"}</b>
        {line ? (
          <>
            {" "}
            on{" "}
            <button type="button" onClick={() => jumpTo(line)} className="rounded font-medium text-foreground underline decoration-neg/60 underline-offset-4 outline-none hover:decoration-neg focus-visible:ring-2 focus-visible:ring-ring">
              line {line}
            </button>
          </>
        ) : null}
        {error && <p className="truncate text-[12px] text-faint">{kind ? error.message.slice(kind.length).replace(/^:\s*/, "") : error.message}</p>}
      </Row>
      {error?.trace && (
        <li>
          <details className="ml-11 rounded-control bg-panel ring-1 ring-line">
            <summary className="cursor-pointer px-3 py-1.5 text-[12px] text-faint outline-none focus-visible:ring-2 focus-visible:ring-ring">Traceback</summary>
            <pre className="max-h-64 overflow-auto px-3 pb-3 font-mono text-[11px] whitespace-pre-wrap text-muted-foreground select-text">{error.trace}</pre>
          </details>
        </li>
      )}
    </>
  );
}
