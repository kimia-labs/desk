import { useReducer } from "react";
import { source } from "@/data/source";
import { formatCompactUsd, formatNumber, shortKey } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import type { MarketRef } from "@/model";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };

/** 3 credits a call. */
const POLL_MS = 300_000;

function View({ market }: { config: Config; market: MarketRef }) {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.tokenHolders(market.symbol), POLL_MS, [market.symbol, attempt]);
  if (!data) {
    if (!error) return <WidgetLoading />;
    if (error.code === "not_found") return <WidgetEmpty message={cgErrorCopy(error)} />;
    return <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
  }
  const first = data.history[0]?.count;
  const change = data.count !== undefined && first !== undefined ? data.count - first : undefined;
  const d = data.distribution;
  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <div className="flex items-center gap-2 border-b border-line px-3 py-2">
        <span>Holders {data.count === undefined ? "unknown" : formatNumber(data.count, 0)}</span>
        {change !== undefined && (
          <span className={change < 0 ? "text-neg" : "text-pos"}>
            {change >= 0 ? "+" : ""}
            {formatNumber(change, 0)} 7d
          </span>
        )}
      </div>
      {d && (
        <div className="border-b border-line px-3 py-1.5 text-muted-foreground">
          Top 10 {formatNumber(d.top10, 1)}% · 11–20 {formatNumber(d.top11to20, 1)}% · 21–40 {formatNumber(d.top21to40, 1)}% · rest {formatNumber(d.rest, 1)}%
        </div>
      )}
      {data.top.length === 0 ? (
        <WidgetEmpty message="No top holders listed." />
      ) : (
        <table className="w-full">
          <tbody>
            {data.top.map((h, i) => (
              <tr key={h.address} className="border-b border-line/50">
                <td className="px-3 py-1 text-muted-foreground tabular-nums">{i + 1}</td>
                <td className="py-1 font-mono">{shortKey(h.address)}</td>
                <td className="py-1">{h.label && <span className="rounded bg-panel-2 px-1.5 text-[10px] text-muted-foreground">{h.label}</span>}</td>
                <td className="px-3 py-1 text-right font-mono tabular-nums">{formatNumber(h.pct, 2)}%</td>
                <td className="px-3 py-1 text-right font-mono text-muted-foreground tabular-nums">{h.usd === undefined ? "" : formatCompactUsd(h.usd)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

const holders: WidgetModule<Config> = {
  type: "holders",
  title: "Holders",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Follows the linked spot token. Pools are labelled.</p>,
  View,
  group: "Market data",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default holders;
