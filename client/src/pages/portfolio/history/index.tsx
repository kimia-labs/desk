import { useMemo, useState } from "react";
import { IconTableExport } from "@tabler/icons-react";
import { toast } from "sonner";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { FilterSelect } from "@/components/FilterSelect";
import { MarketName } from "@/components/MarketName";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { source, toErrorDto } from "@/data/source";
import type { VenueHistory } from "@/gen";
import { afterFee } from "@/lib/fills";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import { dayStart, monthlyPnl, passes, taxCsv, taxRows, type MonthPnl, type TradeFilter } from "@/lib/tradeHistory";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";
import { useAccount } from "@/store/account";
import { journalRows, useWalletEntries, type JournalRow } from "@/store/journal";
import { marketById } from "@/store/market";

const POLL_MS = 300_000;
const PAGE = 50;
const DAY_MS = 86_400_000;
const EMPTY: VenueHistory[] = [];

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap tabular-nums";
// under half a cent shows as $0.00: no gain, no loss
const tone = (v: number) => (Math.abs(v) < 0.005 ? "text-muted-foreground" : v > 0 ? "text-pos" : "text-neg");
const nameOf = (r: { venue: Venue; symbol: string }) => marketById(`${r.venue}:${r.symbol}`)?.name ?? r.symbol;
const utc = (at: number) => new Date(at).toISOString().slice(0, 16).replace("T", " ");

/** Since when a venue's trades are all here. */
function reach({ venue, from }: VenueHistory): string {
  const since = from === null ? "not read yet" : from === 0 ? "every trade" : `every trade since ${utc(from)} UTC, older ones may be missing`;
  return `${VENUE_LABEL[venue]}: ${since}`;
}

/** Every trade Desk could read, what each month made, and the tax file. */
export function HistorySection() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const hyperliquid = useAccount((s) => s.wallet.hyperliquid);
  const entries = useWalletEntries();
  const { data, error, loading } = usePoll(() => source.tradeHistory(), POLL_MS, [pubkey, hyperliquid]);
  const [venue, setVenue] = useState<Venue | "all">("all");
  const [symbol, setSymbol] = useState("all");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [shown, setShown] = useState(PAGE);

  const history = data ?? EMPTY;
  const all = useMemo(() => journalRows(history.flatMap((v) => v.fills).map(afterFee), entries, history.map((v) => v.venue)), [history, entries]);
  const symbols = useMemo(() => [...new Map(all.map((r) => [r.symbol, nameOf(r)]))].sort((a, b) => a[1].localeCompare(b[1])), [all]);
  const lastDay = dayStart(to);
  const filter: TradeFilter = { venue, symbol, from: dayStart(from), to: lastDay === undefined ? undefined : lastDay + DAY_MS };
  const rows = all.filter((r) => passes(r, filter));
  const problems = history.filter((v) => v.problem).map((v) => `${VENUE_LABEL[v.venue]} is not up to date: ${v.problem}`);

  async function exportTax() {
    const csv = taxCsv(taxRows(history, entries, filter), nameOf);
    try {
      await source.tradesCsvOpen(`desk-tax-${new Date().toISOString().slice(0, 19).replace(/[T:]/g, "-")}`, csv);
    } catch (e) {
      toast.error("Couldn't export the tax file", { description: toErrorDto(e).message });
    }
  }

  const aside = (
    <Button variant="ghost" size="xs" disabled={!data || rows.length === 0} onClick={exportTax}>
      <IconTableExport aria-hidden /> Tax CSV
    </Button>
  );
  if (loading)
    return (
      <Panel id="history" title="Trade history" aside={aside}>
        <WidgetLoading rows={3} />
        <p className="px-4 pb-3 text-[11px] text-muted-foreground">Reading all your trades. The first time can take a few minutes.</p>
      </Panel>
    );
  return (
    <Panel id="history" title="Trade history" aside={aside}>
      <div className="flex flex-wrap items-center gap-2 px-4 pt-3 text-[12px]">
        <FilterSelect label="Venue" all="All venues" value={venue} onChange={(v) => setVenue(v as Venue | "all")} options={[...history.map((v) => v.venue), "solana" as const].map((v) => [v, VENUE_LABEL[v]])} />
        <FilterSelect label="Market" all="All markets" value={symbol} onChange={setSymbol} options={symbols} />
        <Input type="date" aria-label="From (UTC)" max={to || undefined} value={from} onChange={(e) => setFrom(e.target.value)} className="h-7 w-32 text-[12px]" />
        <span className="text-muted-foreground">to</span>
        <Input type="date" aria-label="To (UTC)" min={from || undefined} value={to} onChange={(e) => setTo(e.target.value)} className="h-7 w-32 text-[12px]" />
        <span className="ml-auto text-muted-foreground tabular-nums">{formatNumber(rows.length, 0)} trades</span>
      </div>
      {rows.length === 0 ? (
        <WidgetEmpty message={all.length ? "No trades match the filter" : "No trades yet"} />
      ) : (
        <div className="grid grid-cols-1 gap-4 p-3 text-[12px] xl:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
          <Months months={monthlyPnl(history, entries, filter)} />
          <div className="min-w-0 overflow-auto">
            <Trades rows={rows.slice(0, shown)} />
            {rows.length > shown && (
              <Button variant="ghost" size="xs" className="mt-2" onClick={() => setShown((n) => n + PAGE * 4)}>
                Show more
              </Button>
            )}
          </div>
        </div>
      )}
      <p className="px-4 pb-3 text-[11px] text-muted-foreground">
        {error && <span role="status" className="text-neg">Trades not up to date: {error.message}. </span>}
        {problems.length > 0 && <span role="status" className="text-warn">{problems.join(". ")}. </span>}
        {history.map(reach).join(". ")}. Solana spot: only trades made in Desk. Predictions are not included. Times and months are UTC. The tax file is a list of your trades, not tax advice: check it with a tax professional.
      </p>
    </Panel>
  );
}

function Months({ months }: { months: MonthPnl[] }) {
  return (
    <div className="min-w-0 overflow-auto">
      <table className="w-full" aria-label="PnL by month">
        <thead className="border-b border-line">
          <tr>
            {["Month", "Closed perps", "Funding", "Spot", "Net"].map((h) => (
              <th key={h} className={th}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {months.map((m) => (
            <tr key={m.month} className="h-[var(--row-h)] hover:bg-panel-2/50">
              <td className={td}>
                {m.month}
                {m.isPartial && <span className="ml-1.5 text-warn" title="Older trades or funding of this month may be missing">partial</span>}
              </td>
              <td className={cn(td, tone(m.realized))}>{formatSignedUsd(m.realized)}</td>
              <td className={cn(td, tone(m.funding))}>{formatSignedUsd(m.funding)}</td>
              <td className={cn(td, tone(m.spot))} title={m.unknown ? `Sales left out, cost unknown: ${m.unknown}` : undefined}>
                {formatSignedUsd(m.spot)}
                {m.unknown > 0 && <span className="text-warn">*</span>}
              </td>
              <td className={cn(td, "font-medium", tone(m.net))}>{formatSignedUsd(m.net)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="px-2 pt-2 text-[11px] text-muted-foreground">After fees and funding. Open positions are not counted.</p>
    </div>
  );
}

function Trades({ rows }: { rows: JournalRow[] }) {
  return (
    <table className="w-full" aria-label="Trades">
      <thead className="border-b border-line">
        <tr>
          {["Time (UTC)", "Market", "Side", "Size", "Price", "Fee", "PnL"].map((h) => (
            <th key={h} className={th}>
              {h}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={`${r.key}:${r.side}`} className="h-[var(--row-h)] hover:bg-panel-2/50">
            <td className={cn(td, "text-muted-foreground")}>{utc(r.at)}</td>
            <td className={cn(td, "font-medium")}>
              <MarketName venue={r.venue} symbol={r.symbol} />
            </td>
            <td className={cn(td, "capitalize", r.side === "buy" ? "text-pos" : "text-neg")}>{r.side}</td>
            <td className={td}>{formatNumber(r.size, r.size < 1 ? 4 : 2)}</td>
            <td className={td}>{formatNumber(r.px, marketById(`${r.venue}:${r.symbol}`)?.decimals ?? 2)}</td>
            <td className={td}>{r.fee === undefined ? "—" : formatUsd(r.fee)}</td>
            <td className={cn(td, r.pnl == null ? "text-muted-foreground" : tone(r.pnl))}>{r.pnl === undefined ? "—" : r.pnl === null ? "cost unknown" : formatSignedUsd(r.pnl)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
