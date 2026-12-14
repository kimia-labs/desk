import { VenueLogo } from "@/components/market";
import { Input } from "@/components/ui/input";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { formatNumber, formatSignedUsd, formatTimeAgo, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { Panel } from "@/pages/portfolio/Panel";
import { journalRows, useJournal, type JournalRow } from "@/store/journal";
import { marketById } from "@/store/market";
import { FILL_VENUES, useFills } from "@/widgets/fills";

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const num = "font-mono tabular-nums";

/** Venue fills and recorded swaps with PnL, plus your notes and tags (local only). */
export function JournalSection() {
  const { fills, error } = useFills();
  const entries = useJournal((s) => s.entries);

  let body;
  if (!fills && !error) body = <WidgetLoading rows={3} />;
  else {
    const rows = journalRows(fills ?? [], entries, FILL_VENUES);
    body = rows.length ? <JournalTable rows={rows} /> : <WidgetEmpty message="No trades yet" />;
  }
  return (
    <div id="journal">
      <Panel title="Journal">
        <div className="min-h-40 text-[12px]">
          {body}
          {error && <p className="px-4 pb-2 text-[11px] text-muted-foreground">Venue fills unavailable: {error}</p>}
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
                  <span className="inline-flex items-center gap-1.5">
                    <VenueLogo venue={r.venue} /> {market?.name ?? r.symbol}
                  </span>
                </td>
                <td className={cn(td, "capitalize", r.side === "buy" ? "text-pos" : "text-neg")}>{r.side}</td>
                <td className={cn(td, num)}>{formatNumber(r.size, r.size < 1 ? 4 : 2)}</td>
                <td className={cn(td, num)}>{formatNumber(r.px, market?.decimals ?? 2)}</td>
                <td className={cn(td, num)}>{formatUsd(r.fee)}</td>
                <td className={cn(td, num, (r.pnl ?? 0) >= 0 ? "text-pos" : "text-neg")}>{r.pnl === undefined ? "—" : formatSignedUsd(r.pnl)}</td>
                <td className="px-2">
                  {/* keyed by value: the persisted store can hydrate after first render */}
                  <Input
                    key={note?.notes}
                    aria-label="Notes"
                    defaultValue={note?.notes}
                    onBlur={(e) => annotate(r.key, { notes: e.target.value })}
                    className="h-7 min-w-40 text-[12px]"
                  />
                </td>
                <td className="px-2">
                  <Input
                    key={note?.tags?.join()}
                    aria-label="Tags, comma separated"
                    defaultValue={note?.tags?.join(", ")}
                    onBlur={(e) => annotate(r.key, { tags: e.target.value.split(",").map((t) => t.trim()).filter(Boolean) })}
                    className="h-7 min-w-28 text-[12px]"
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
