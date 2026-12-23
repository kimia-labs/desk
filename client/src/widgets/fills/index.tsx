import { useCallback, useEffect, useState } from "react";
import { VenueLogo } from "@/components/market";
import { formatNumber, formatSignedUsd, formatTimeAgo, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Fill, type Venue } from "@/model";
import { WalletGate, WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import { VENUES, marketById } from "@/store/market";
import { useUi } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";

// shortcut: only Pacifica has a fills source, add venues as crates grow history endpoints
export const FILL_VENUES: Venue[] = ["pacifica"];
const POLL_MS = 30_000;
const UNSUPPORTED = VENUES.filter((v) => !FILL_VENUES.includes(v)).map((v) => VENUE_LABEL[v]);

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 whitespace-nowrap";
const row = "h-[var(--row-h)]";
const num = "font-mono tabular-nums";

/** Own fills across FILL_VENUES, newest first, polled. */
export function useFills() {
  const [fills, setFills] = useState<Fill[]>();
  const [error, setError] = useState<string>();

  const load = useCallback(() => {
    Promise.all(FILL_VENUES.map((v) => source.fills(v)))
      .then((all) => {
        setFills(all.flat().sort((a, b) => b.at - a.at));
        setError(undefined);
      })
      .catch((e) => setError(toErrorDto(e).message));
  }, []);

  useEffect(() => {
    load();
    const t = setInterval(load, POLL_MS);
    return () => clearInterval(t);
  }, [load]);
  return { fills, error, load };
}

function openJournal() {
  useUi.getState().set({ view: "portfolio" });
  requestAnimationFrame(() => document.getElementById("journal")?.scrollIntoView({ behavior: "smooth" }));
}

function Fills() {
  const now = useNow();
  const { fills, error, load } = useFills();

  if (error && !fills) return <WidgetError message={`Fills unavailable: ${error}`} onRetry={load} />;
  if (!fills) return <WidgetLoading />;
  const note = (
    <p className="flex px-2 pt-2 text-[11px] text-muted-foreground">
      {UNSUPPORTED.join(", ")}: fills not supported yet.
      <button type="button" onClick={openJournal} className="ml-auto text-foreground hover:underline">
        Journal
      </button>
    </p>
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
                  <span className="inline-flex items-center gap-1.5">
                    <VenueLogo venue={f.venue} /> {market?.name ?? f.symbol}
                  </span>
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
              Realized PnL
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
  Settings: () => <p className="text-[12px] text-muted-foreground">Your last 100 fills per venue with realized PnL.</p>,
  View: () => (
    <WalletGate action="see your fills">
      <Fills />
    </WalletGate>
  ),
};

export default fills;
