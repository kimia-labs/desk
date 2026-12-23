import { useState } from "react";
import { IconTableExport } from "@tabler/icons-react";
import { toast } from "sonner";
import { WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { FilterSelect } from "@/components/FilterSelect";
import { MarketName } from "@/components/MarketName";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import type { OrderLogEntry, OrderOutcomeKind } from "@/gen";
import { formatNumber, shortKey } from "@/lib/format";
import { ACTION_LABEL, FROM_LABEL, OUTCOME_LABEL, filterLog, orderLogCsv } from "@/lib/orderLog";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";
import { useAccount } from "@/store/account";
import { VENUES } from "@/store/market";

const POLL_MS = 10_000;
const PAGE = 50;
const LOG_VENUES: Venue[] = [...VENUES, "solana"];

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap tabular-nums";
const TONE: Record<OrderOutcomeKind, string> = { sent: "text-warn", accepted: "", refused: "text-neg", unknown: "text-warn" };

/** Everything Desk sent to a venue, and the answer. */
export function OrderLogSection() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const [tries, setTries] = useState(0);
  const { data: log, error } = usePoll(() => source.orderLog(), POLL_MS, [tries]);
  const [isEveryWallet, setEveryWallet] = useState(false);
  const [venue, setVenue] = useState("all");
  const [from, setFrom] = useState("all");
  const [outcome, setOutcome] = useState("all");
  const [shown, setShown] = useState(PAGE);
  const rows = filterLog(log ?? [], { wallet: isEveryWallet ? undefined : (pubkey ?? undefined), venue, from, outcome });

  async function exportCsv() {
    try {
      await source.tradesCsvOpen(`order-log-${new Date().toISOString().slice(0, 19).replace(/[T:]/g, "-")}`, orderLogCsv(rows));
    } catch (e) {
      toast.error("Couldn't export the order log", { description: toErrorDto(e).message });
    }
  }

  const aside = (
    <>
      <Button size="xs" variant={isEveryWallet ? "secondary" : "ghost"} aria-pressed={isEveryWallet} onClick={() => setEveryWallet(!isEveryWallet)}>
        All wallets
      </Button>
      <Button variant="ghost" size="xs" disabled={rows.length === 0} onClick={exportCsv}>
        <IconTableExport aria-hidden /> Export CSV
      </Button>
    </>
  );
  const body = !log ? error ? <WidgetError message={error.message} onRetry={() => setTries((n) => n + 1)} /> : <WidgetLoading rows={3} /> : rows.length ? <Log rows={rows.slice(0, shown)} hasWallet={isEveryWallet} /> : <WidgetEmpty message={log.length ? "Nothing matches the filter" : "No orders sent yet"} />;
  return (
    <Panel id="order-log" title="Order log" aside={aside}>
      <div className="flex flex-wrap items-center gap-2 px-4 pt-3 text-[12px]">
        <FilterSelect label="Venue" all="All venues" value={venue} onChange={setVenue} options={LOG_VENUES.map((v) => [v, VENUE_LABEL[v]])} />
        <FilterSelect label="Sent from" all="Any source" value={from} onChange={setFrom} options={Object.entries(FROM_LABEL)} />
        <FilterSelect label="Outcome" all="Any outcome" value={outcome} onChange={setOutcome} options={Object.entries(OUTCOME_LABEL)} />
        <span className="ml-auto text-muted-foreground tabular-nums">{formatNumber(rows.length, 0)} lines</span>
      </div>
      <div className="min-h-40 overflow-auto p-3 text-[12px]">
        {body}
        {rows.length > shown && (
          <Button variant="ghost" size="xs" className="mt-2" onClick={() => setShown((n) => n + PAGE * 4)}>
            Show more
          </Button>
        )}
      </div>
      <p className="px-4 pb-3 text-[11px] text-muted-foreground">
        Every order, cancel, stop and swap sent from this Mac, with the ones that were refused. Kept on this Mac only, without keys or signatures. The oldest lines go after about 100,000 orders.
      </p>
    </Panel>
  );
}

function Log({ rows, hasWallet }: { rows: OrderLogEntry[]; hasWallet: boolean }) {
  const heads = ["Time", ...(hasWallet ? ["Wallet"] : []), "Market", "Action", "Order", "From", "Outcome", "Answer", "Took", "Order id"];
  return (
    <table className="w-full" aria-label="Order log">
      <thead className="border-b border-line">
        <tr>
          {heads.map((h) => (
            <th key={h} className={th}>
              {h}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((e) => (
          <tr key={e.id} className="h-[var(--row-h)] hover:bg-panel-2/50">
            <td className={cn(td, "text-muted-foreground")}>{new Date(e.at).toLocaleString()}</td>
            {hasWallet && <td className={td}>{e.wallet ? shortKey(e.wallet) : "—"}</td>}
            <td className={td}>{e.symbol ? <MarketName venue={e.venue} symbol={e.symbol} /> : VENUE_LABEL[e.venue]}</td>
            <td className={td}>{ACTION_LABEL[e.action]}</td>
            <td className={td}>
              <span className="block max-w-72 truncate" title={e.what}>{e.what}</span>
            </td>
            <td className={td}>{FROM_LABEL[e.from]}</td>
            <td className={cn(td, TONE[e.outcome])}>{OUTCOME_LABEL[e.outcome]}</td>
            <td className={td}>
              <span className="block max-w-96 truncate" title={e.answer ?? undefined}>{e.answer ?? "—"}</span>
            </td>
            <td className={td}>{e.latencyMs === null ? "—" : `${formatNumber(e.latencyMs, 0)} ms`}</td>
            <td className={td}>
              <span className="block max-w-32 truncate" title={e.venueOrderId ?? undefined}>{e.venueOrderId ?? "—"}</span>
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
