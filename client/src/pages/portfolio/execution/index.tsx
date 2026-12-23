import { TokenIcon } from "@/components/TokenIcon";
import { CoinIcon } from "@/components/market";
import { CoinGeckoCredit } from "@/components/CoinGecko";
import { useState } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { executionReport, SPOT_LOOKBACK_SECS, type ExecReport, type ExecRow } from "@/lib/execution";
import { useFills } from "@/lib/fills";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Candle, type Fill, type JournalEntry, type Venue } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";
import { entryFee } from "@/store/journal";

// Past bars never change; refetch rarely.
const POLL_MS = 10 * 60_000;

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const num = "tabular-nums";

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

export function ExecutionSection({ entries }: { entries: JournalEntry[] }) {
  const { fills } = useFills();
  const [retry, setRetry] = useState(0);
  const candles = usePoll(() => spotCandles(entries), POLL_MS, [entries, retry]);
  const report = executionReport(entries, (e) => candles.data?.[e.id] ?? []);
  const hasSpot = entries.some((e) => e.venue === "solana");

  return (
    <Panel title="Execution · time, slippage and fee per order" aside={hasSpot && <CoinGeckoCredit />}>
      <div className="min-h-40 overflow-auto p-3 text-[12px]">
        {hasSpot && candles.error && <WidgetError message={cgErrorCopy(candles.error)} onRetry={() => setRetry((n) => n + 1)} />}
        {hasSpot && candles.loading ? (
          <WidgetLoading rows={3} />
        ) : entries.length === 0 ? (
          <WidgetEmpty message="No trades sent from Desk yet." />
        ) : (
          <>
            <Summary report={report} />
            <Trades entries={entries} report={report} fills={fills ?? []} />
            <p className="pt-2 text-[11px] text-muted-foreground">
              Time runs from submit to the venue's answer, without Touch ID or review. Phoenix and Jupiter include on-chain confirmation; Hyperliquid is the API's answer; Pacifica includes checking the order's state right after it. — = not known.
            </p>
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
      <Stat label="Priced trades" value={String(report.rows.length)} />
      <Stat label="No fair price" value={String(report.excluded)} />
      {groups.map(([k, b]) => (
        <Stat key={k} label={`Median · ${k}`} value={`${formatNumber(b, 1)} bps`} />
      ))}
      {Object.entries(report.medianMs).map(([v, ms]) => (
        <Stat key={v} label={`Median time · ${VENUE_LABEL[v as Venue]}`} value={`${formatNumber(ms, 0)} ms`} />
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

/** Every recorded order, newest first; slippage only where a fair price is known. */
function Trades({ entries, report, fills }: { entries: JournalEntry[]; report: ExecReport; fills: Fill[] }) {
  const priced = new Map(report.rows.map((r) => [r.entry.id, r]));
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
          <th className={th}>Fee</th>
          <th className={th}>Time to answer</th>
        </tr>
      </thead>
      <tbody>
        {[...entries].reverse().map((e) => (
          <TradeRow key={e.id} entry={e} priced={priced.get(e.id)} fee={entryFee(e, fills)} />
        ))}
      </tbody>
    </table>
  );
}

function TradeRow({ entry: e, priced: r, fee }: { entry: JournalEntry; priced?: ExecRow; fee?: number }) {
  return (
    <tr className="h-[var(--row-h)]">
      <td className={cn(td, num, "text-muted-foreground")}>{new Date(e.at).toLocaleString()}</td>
      <td className={td}>{VENUE_LABEL[e.venue]}</td>
      <td className={cn(td, "font-medium")}>{e.venue === "solana" ? <TokenIcon mint={e.market.symbol} symbol={e.market.symbol} /> : <CoinIcon symbol={e.market.symbol} size={16} className="mr-1.5 inline-flex align-middle" />}{e.market.symbol}</td>
      <td className={cn(td, "capitalize", e.side === "buy" ? "text-pos" : "text-neg")}>{e.side}</td>
      <td className={cn(td, num)}>{formatNumber(e.fillPx, 4)}</td>
      {r ? (
        <>
          <td className={cn(td, num)}>
            {formatNumber(r.fairPx, 4)}
            {r.basis === "mark" && <span className="ml-1 text-muted-foreground">vs mark</span>}
          </td>
          <td className={cn(td, num, r.bps > 0 ? "text-neg" : "text-pos")}>{formatNumber(r.bps, 1)} bps</td>
          <td className={cn(td, num, r.costUsd > 0 ? "text-neg" : "text-pos")}>{formatSignedUsd(r.costUsd)}</td>
        </>
      ) : (
        <>
          <td className={td}>—</td>
          <td className={td}>—</td>
          <td className={td}>—</td>
        </>
      )}
      <td className={cn(td, num)}>{fee === undefined ? "—" : formatUsd(fee, fee > 0 && fee < 0.01 ? 4 : 2)}</td>
      <td className={cn(td, num)}>{e.latencyMs === undefined ? "—" : `${formatNumber(e.latencyMs, 0)} ms`}</td>
    </tr>
  );
}
