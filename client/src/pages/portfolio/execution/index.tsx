import { useState } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { executionReport, SPOT_LOOKBACK_SECS, type ExecReport, type ExecRow } from "@/lib/execution";
import { formatNumber, formatSignedUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Candle, type JournalEntry, type Venue } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";

// Past bars never change; refetch rarely.
const POLL_MS = 10 * 60_000;
const NO_ENTRIES: JournalEntry[] = [];

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const num = "font-mono tabular-nums";

async function spotCandles(entries: JournalEntry[]): Promise<Record<string, Candle[]>> {
  const pools: Record<string, Promise<string | undefined>> = {};
  const poolOf = (mint: string) => (pools[mint] ??= source.tokenOverview(mint).then((o) => o.market.pool));
  const spot = entries.filter((e) => e.venue === "solana" && e.blockTime !== undefined);
  const pairs = await Promise.all(
    spot.map(async (e) => {
      const pool = await poolOf(e.market.symbol);
      const t = e.blockTime!;
      return [e.id, pool ? await source.poolCandles(pool, "1s", t - SPOT_LOOKBACK_SECS, t) : []] as const;
    }),
  );
  return Object.fromEntries(pairs);
}

// shortcut: portfolio mounts this without entries until journal #72 exposes them.
export function ExecutionSection({ entries = NO_ENTRIES }: { entries?: JournalEntry[] }) {
  const [retry, setRetry] = useState(0);
  const candles = usePoll(() => spotCandles(entries), POLL_MS, [entries, retry]);
  const report = executionReport(entries, (e) => candles.data?.[e.id] ?? []);
  const hasSpot = entries.some((e) => e.venue === "solana");

  return (
    <Panel title="Execution · slippage vs fair price" aside={hasSpot && <span className="text-[10px] text-faint">Data by CoinGecko</span>}>
      <div className="min-h-40 overflow-auto p-3 text-[12px]">
        {hasSpot && candles.error && <WidgetError message={cgErrorCopy(candles.error)} onRetry={() => setRetry((n) => n + 1)} />}
        {hasSpot && candles.loading ? (
          <WidgetLoading rows={3} />
        ) : report.rows.length === 0 ? (
          <WidgetEmpty message={report.excluded ? `No fair price for ${report.excluded} trade(s).` : "No trades yet."} />
        ) : (
          <>
            <Summary report={report} />
            <Trades rows={report.rows} />
          </>
        )}
      </div>
    </Panel>
  );
}

function Summary({ report }: { report: ExecReport }) {
  const groups = [
    ...Object.entries(report.medianBps.byVenue).map(([v, b]) => [VENUE_LABEL[v as Venue], b] as const),
    ...Object.entries(report.medianBps.bySize),
  ];
  return (
    <dl className="mb-3 flex flex-wrap gap-x-6 gap-y-1">
      <Stat label="Total cost" value={formatSignedUsd(report.totalCostUsd)} />
      <Stat label="Trades" value={String(report.rows.length)} />
      <Stat label="No fair price" value={String(report.excluded)} />
      {groups.map(([k, b]) => (
        <Stat key={k} label={`Median · ${k}`} value={`${formatNumber(b, 1)} bps`} />
      ))}
    </dl>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt className="text-[11px] text-muted-foreground">{label}</dt>
      <dd className={num}>{value}</dd>
    </div>
  );
}

function Trades({ rows }: { rows: ExecRow[] }) {
  return (
    <table className="w-full">
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Time</th>
          <th className={th}>Venue</th>
          <th className={th}>Market</th>
          <th className={th}>Side</th>
          <th className={th}>Fill</th>
          <th className={th}>Fair</th>
          <th className={th}>Slippage</th>
          <th className={th}>Cost</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r.entry.id} className="h-[var(--row-h)]">
            <td className={cn(td, num, "text-muted-foreground")}>{new Date(r.entry.at).toLocaleString()}</td>
            <td className={td}>{VENUE_LABEL[r.entry.venue]}</td>
            <td className={cn(td, "font-medium")}>{r.entry.market.symbol}</td>
            <td className={cn(td, "capitalize", r.entry.side === "buy" ? "text-pos" : "text-neg")}>{r.entry.side}</td>
            <td className={cn(td, num)}>{formatNumber(r.entry.fillPx, 4)}</td>
            <td className={cn(td, num)}>
              {formatNumber(r.fairPx, 4)}
              {r.basis === "mark" && <span className="ml-1 text-muted-foreground">vs mark</span>}
            </td>
            <td className={cn(td, num, r.bps > 0 ? "text-neg" : "text-pos")}>{formatNumber(r.bps, 1)} bps</td>
            <td className={cn(td, num, r.costUsd > 0 ? "text-neg" : "text-pos")}>{formatSignedUsd(r.costUsd)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
