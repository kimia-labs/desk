import { ExportCsvButton } from "@/components/ExportCsvButton";
import { MarketName } from "@/components/MarketName";
import { Input } from "@/components/ui/input";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { FILL_LIMIT_NOTE, useFills } from "@/lib/fills";
import { formatNumber, formatSignedUsd, formatTimeAgo, formatUsd } from "@/lib/format";
import { useUnconfirmedSwaps } from "@/lib/spotTrade";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { Panel } from "@/pages/portfolio/Panel";
import { journalRows, useJournal, useWalletEntries, type JournalRow } from "@/store/journal";
import { marketById } from "@/store/market";

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const num = "tabular-nums";

/** Reads as text in the row, as a field on hover and focus; shorter than the row so neighbours never touch. */
const cellInput = "-mx-2 h-6 rounded-md px-2 text-[12px] md:text-[12px] placeholder:text-faint hover:bg-panel-2 focus-visible:bg-panel-2 dark:bg-transparent dark:hover:bg-panel-2 dark:focus-visible:bg-panel-2";

/** Venue fills and recorded swaps with PnL, plus your notes and tags (local only). */
export function JournalSection() {
  const { fills, loaded, error } = useFills();
  const entries = useWalletEntries();
  const waiting = useUnconfirmedSwaps((s) => s.waiting);

  const isLoading = !fills && !error;
  const rows = isLoading ? [] : journalRows(fills ?? [], entries, loaded);
  const body = isLoading ? <WidgetLoading rows={3} /> : rows.length ? <JournalTable rows={rows} /> : <WidgetEmpty message="No trades yet" />;
  return (
    <div id="journal">
      <Panel title="Journal" aside={<ExportCsvButton name="journal" rows={rows} />}>
        <div className="min-h-40 text-[12px]">
          {body}
          <p className="px-4 pb-2 text-[11px] text-muted-foreground">
            {error && <span role="status" className="text-neg">{error}. </span>}
            {waiting > 0 && <span role="status" className="text-warn">{waiting === 1 ? "1 swap isn't" : `${waiting} swaps aren't`} confirmed yet. Desk keeps checking. </span>}
            {FILL_LIMIT_NOTE} Older trades sent from Desk stay listed. PnL is after fees.
          </p>
        </div>
      </Panel>
    </div>
  );
}

function JournalTable({ rows }: { rows: JournalRow[] }) {
  const now = useNow();
  const notes = useJournal((s) => s.notes);
  const annotate = useJournal((s) => s.annotate);
  return (
    <div className="overflow-auto p-3">
      <table className="w-full">
        <thead className="border-b border-line">
          <tr>
            {["Time", "Market", "Side", "Size", "Price", "Fee", "PnL", "Notes", "Tags"].map((h) => (
              <th key={h} className={th}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => {
            const market = marketById(`${r.venue}:${r.symbol}`);
            const note = notes[r.key];
            return (
              <tr key={r.key} className="h-[var(--row-h)] hover:bg-panel-2/50">
                <td className={cn(td, num, "text-muted-foreground")} title={new Date(r.at).toLocaleString()}>
                  {formatTimeAgo(r.at, now)}
                </td>
                <td className={cn(td, "font-medium")}>
                  <MarketName venue={r.venue} symbol={r.symbol} />
                </td>
                <td className={cn(td, "capitalize", r.side === "buy" ? "text-pos" : "text-neg")}>{r.side}</td>
                <td className={cn(td, num)}>{formatNumber(r.size, r.size < 1 ? 4 : 2)}</td>
                <td className={cn(td, num)}>{formatNumber(r.px, market?.decimals ?? 2)}</td>
                <td className={cn(td, num)}>{r.fee === undefined ? "—" : formatUsd(r.fee)}</td>
                <td className={cn(td, num, r.pnl == null ? "text-muted-foreground" : r.pnl >= 0 ? "text-pos" : "text-neg")} title={r.pnl === null ? "Sold tokens that weren't bought in Desk" : undefined}>{r.pnl === undefined ? "—" : r.pnl === null ? "cost unknown" : formatSignedUsd(r.pnl)}</td>
                <td className="px-2">
                  {/* keyed by value: the persisted store can hydrate after first render */}
                  <Input
                    key={note?.notes}
                    aria-label="Notes"
                    placeholder="Add note"
                    defaultValue={note?.notes}
                    onBlur={(e) => annotate(r.key, { notes: e.target.value })}
                    className={cn(cellInput, "min-w-40")}
                  />
                </td>
                <td className="px-2">
                  <Input
                    key={note?.tags?.join()}
                    aria-label="Tags, comma separated"
                    placeholder="Add tags"
                    defaultValue={note?.tags?.join(", ")}
                    onBlur={(e) => annotate(r.key, { tags: e.target.value.split(",").map((t) => t.trim()).filter(Boolean) })}
                    className={cn(cellInput, "min-w-28")}
                  />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
