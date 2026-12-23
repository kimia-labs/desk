import { useState } from "react";
import { IconExternalLink } from "@tabler/icons-react";
import { WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { FilterSelect } from "@/components/FilterSelect";
import { Button } from "@/components/ui/button";
import { source } from "@/data/source";
import { formatSignedUsd } from "@/lib/format";
import { openExternal } from "@/lib/persist";
import { KIND_LABEL, assetName, explorerUrl, transferRows, type TransferRow } from "@/lib/transfers";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL } from "@/model";
import { Panel } from "@/pages/portfolio/Panel";
import { useAccount } from "@/store/account";
import { VENUES } from "@/store/market";

const OWN_POLL_MS = 15_000;
const VENUE_POLL_MS = 300_000;
const PAGE = 50;

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap tabular-nums";
const TONE: Record<TransferRow["status"], string> = { done: "", waiting: "text-warn", failed: "text-neg" };

/** Money in and out: what the venues list, and what Desk sent. */
export function TransfersSection() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const hyperliquid = useAccount((s) => s.wallet.hyperliquid);
  const [tries, setTries] = useState(0);
  const own = usePoll(() => source.ownTransfers(), OWN_POLL_MS, [pubkey, tries]);
  const venues = usePoll(() => source.venueTransfers(), VENUE_POLL_MS, [pubkey, hyperliquid, tries]);
  const [where, setWhere] = useState("all");
  const [kind, setKind] = useState("all");
  const [shown, setShown] = useState(PAGE);

  const all = transferRows(venues.data ?? [], own.data ?? []);
  const rows = all.filter((r) => (where === "all" || (r.venue ?? "wallet") === where) && (kind === "all" || r.kind === kind));
  const error = own.error ?? venues.error;
  const problems = [
    ...(venues.data ?? []).filter((v) => v.problem).map((v) => `${VENUE_LABEL[v.venue]} couldn't be read: ${v.problem}`),
    ...(venues.data ?? []).filter((v) => v.from > 0 && !v.problem).map((v) => `${VENUE_LABEL[v.venue]} is listed since ${new Date(v.from).toLocaleDateString()} only`),
    ...(error && all.length > 0 ? [`Not up to date: ${error.message}`] : []),
  ];
  const isLoading = venues.loading || own.loading;
  const body =
    rows.length > 0 ? (
      <Table rows={rows.slice(0, shown)} />
    ) : error ? (
      <WidgetError message={error.message} onRetry={() => setTries((n) => n + 1)} />
    ) : isLoading ? (
      <WidgetLoading rows={3} />
    ) : (
      <WidgetEmpty message={all.length ? "Nothing matches the filter" : "No deposits, withdrawals or sends yet"} />
    );
  return (
    <Panel id="transfers" title="Transfers">
      <div className="flex flex-wrap items-center gap-2 px-4 pt-3 text-[12px]">
        <FilterSelect label="Where" all="Everywhere" value={where} onChange={setWhere} options={[...VENUES.filter((v) => v !== "jupiter_predict").map((v) => [v, VENUE_LABEL[v]] as const), ["wallet", "Wallet sends"]]} />
        <FilterSelect label="Kind" all="All kinds" value={kind} onChange={setKind} options={Object.entries(KIND_LABEL)} />
        {isLoading && rows.length > 0 && <span className="text-muted-foreground">Reading the venues…</span>}
      </div>
      <div className="min-h-40 overflow-auto p-3 text-[12px]">
        {body}
        {rows.length > shown && (
          <Button variant="ghost" size="xs" className="mt-2" onClick={() => setShown((n) => n + PAGE * 4)}>
            Show more
          </Button>
        )}
      </div>
      <div className="space-y-1 px-4 pb-3 text-[11px] text-muted-foreground">
        {problems.map((p) => (
          <p key={p} className="text-warn">{p}</p>
        ))}
        <p>
          Pacifica gives no transaction ids, so only moves made in Desk have a link there. Hyperliquid shows USDC only. Money others sent to your wallet, and sends made in another app, are not listed.
        </p>
      </div>
    </Panel>
  );
}

function Table({ rows }: { rows: TransferRow[] }) {
  return (
    <table className="w-full" aria-label="Transfers">
      <thead className="border-b border-line">
        <tr>
          {["Time", "Where", "Kind", "Amount", "USD", "To", "Status", "Transaction"].map((h) => (
            <th key={h} className={th}>
              {h}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => {
          const url = explorerUrl(r);
          return (
            <tr key={r.id} className="h-[var(--row-h)] hover:bg-panel-2/50">
              <td className={cn(td, "text-muted-foreground")}>{new Date(r.at).toLocaleString()}</td>
              <td className={td}>{r.venue ? VENUE_LABEL[r.venue] : "Wallet"}</td>
              <td className={td}>{KIND_LABEL[r.kind]}</td>
              <td className={td} title={r.asset}>
                {r.amount > 0 ? "+" : "−"}
                {Math.abs(r.amount).toLocaleString("en-US", { maximumFractionDigits: 9 })} {assetName(r.asset)}
              </td>
              <td className={td}>{r.usd === null ? "—" : formatSignedUsd(r.usd)}</td>
              <td className={cn(td, "select-text font-mono text-[11px]")}>{r.to ?? "—"}</td>
              <td className={cn(td, TONE[r.status])}>
                <span className="block max-w-80 truncate" title={r.note ?? undefined}>
                  {r.said}
                  {r.note && `: ${r.note}`}
                </span>
              </td>
              <td className={td}>
                {url ? (
                  <Button variant="link" size="xs" className="px-0" onClick={() => void openExternal(url)}>
                    Open <IconExternalLink aria-hidden />
                  </Button>
                ) : (
                  "—"
                )}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
