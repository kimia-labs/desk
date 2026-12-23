import { ExportCsvButton } from "@/components/ExportCsvButton";
import { MarketName } from "@/components/MarketName";
import { FILL_LIMIT_NOTE, FILL_VENUES, useFills } from "@/lib/fills";
import { formatNumber, formatSignedUsd, formatTimeAgo, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { VENUE_LABEL } from "@/model";
import { WalletGate, WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { journalRows } from "@/store/journal";
import { VENUES, marketById } from "@/store/market";
import { useUi } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";

const UNSUPPORTED = VENUES.filter((v) => !FILL_VENUES.includes(v)).map((v) => VENUE_LABEL[v]);

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const row = "h-[var(--row-h)]";
const num = "tabular-nums";

function openJournal() {
  useUi.getState().set({ view: "portfolio" });
  requestAnimationFrame(() => document.getElementById("journal")?.scrollIntoView({ behavior: "smooth" }));
}

function Fills() {
  const now = useNow();
  const { fills, loaded, error, load } = useFills();

  if (error && !fills) return <WidgetError message={error} onRetry={load} />;
  if (!fills) return <WidgetLoading />;
  const note = (
    <div className="flex items-start gap-2 px-2 pt-2 text-[11px] text-muted-foreground">
      <p>
        {error && <span role="status" className="text-neg">{error}. </span>}
        {FILL_LIMIT_NOTE} {UNSUPPORTED.join(", ")}: fills not supported yet.
      </p>
      <div className="ml-auto flex shrink-0 items-center gap-2">
        <ExportCsvButton name="fills" rows={journalRows(fills, [], loaded)} />
        <button type="button" onClick={openJournal} className="text-foreground hover:underline">
          Journal
        </button>
      </div>
    </div>
  );
  if (fills.length === 0)
    return (
      <div className="flex h-full flex-col">
        <WidgetEmpty message="No recent fills" />
        {note}
      </div>
    );

  const realized = fills.reduce((s, f) => s + (f.pnlUsd ?? 0), 0);
  return (
    <div className="h-full overflow-auto p-3 text-[12px]">
      <table className="w-full">
        <thead className="border-b border-line">
          <tr>
            <th className={th}>Time</th>
            <th className={th}>Market</th>
            <th className={th}>Side</th>
            <th className={th}>Price</th>
            <th className={th}>Size</th>
            <th className={th}>Fee</th>
            <th className={th}>PnL</th>
          </tr>
        </thead>
        <tbody>
          {fills.map((f) => {
            const market = marketById(`${f.venue}:${f.symbol}`);
            return (
              <tr key={`${f.venue}:${f.id}`} className={cn(row, "hover:bg-panel-2/50")}>
                <td className={cn(td, num, "text-muted-foreground")} title={new Date(f.at).toLocaleString()}>
                  {formatTimeAgo(f.at, now)}
                </td>
                <td className={cn(td, "font-medium")}>
                  <MarketName venue={f.venue} symbol={f.symbol} />
                </td>
                <td className={cn(td, "capitalize", f.side === "buy" ? "text-pos" : "text-neg")}>{f.side}</td>
                <td className={cn(td, num)}>{formatNumber(f.price, market?.decimals ?? 2)}</td>
                <td className={cn(td, num)}>{formatNumber(f.size, f.size < 1 ? 4 : 2)}</td>
                <td className={cn(td, num)}>{formatUsd(f.feeUsd)}</td>
                <td className={cn(td, num, (f.pnlUsd ?? 0) >= 0 ? "text-pos" : "text-neg")}>{f.pnlUsd === undefined ? "—" : formatSignedUsd(f.pnlUsd)}</td>
              </tr>
            );
          })}
        </tbody>
        <tfoot className="border-t border-line">
          <tr className={row}>
            <th scope="row" colSpan={6} className={cn(th, "font-medium")}>
              Realized PnL after fees
            </th>
            <td className={cn(td, num, realized >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(realized)}</td>
          </tr>
        </tfoot>
      </table>
      {note}
    </div>
  );
}

const fills: WidgetModule<Record<string, never>> = {
  type: "fills",
  title: "Fills / PnL",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 8, h: 6 },
  minSize: { w: 4, h: 4 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Your fills with realized PnL. {FILL_LIMIT_NOTE}</p>,
  View: () => (
    <WalletGate action="see your fills">
      <Fills />
    </WalletGate>
  ),
};

export default fills;
