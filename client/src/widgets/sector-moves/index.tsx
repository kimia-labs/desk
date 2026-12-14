import { useReducer } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatCompactUsd, formatPct, formatTimeAgo } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import type { WidgetModule } from "@/widgets/types";
import { heat, strength } from "./heat";

const POLL_MS = 300_000;
const TILES = 24;

function View() {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.sectors(), POLL_MS, [attempt]);
  // Insight errors (off, budget) just hide the list.
  const insights = usePoll(() => source.insights(), POLL_MS, []).data ?? [];
  if (!data) return error ? <WidgetError message={cgErrorCopy(error)} onRetry={retry} /> : <WidgetLoading />;
  const tiles = heat(data, TILES);
  if (tiles.length === 0) return <WidgetEmpty message="No sector moves yet." />;

  return (
    <div className="flex h-full flex-col text-[11px]">
      <div className="flex min-h-0 flex-1 flex-wrap content-start gap-1 overflow-auto p-2">
        {tiles.map((t) => (
          <div
            key={t.id}
            title={`${t.name}: ${formatCompactUsd(t.marketCapUsd)} cap, top ${t.top3.join(", ")}`}
            className="flex min-w-[9ch] flex-col justify-between rounded-md p-1.5"
            style={{
              flexGrow: Math.sqrt(t.marketCapUsd),
              background: `color-mix(in oklch, var(${t.change24h >= 0 ? "--color-pos" : "--color-neg"}) ${Math.round(15 + 50 * strength(t.change24h))}%, transparent)`,
            }}
          >
            <span className="truncate font-medium">{t.name}</span>
            <span className="font-mono tabular-nums">{formatPct(t.change24h)}</span>
          </div>
        ))}
      </div>
      {insights.length > 0 && (
        <ul aria-label="CoinGecko insights" className="max-h-[40%] shrink-0 overflow-y-auto border-t border-border py-1">
          {insights.map((n) => (
            <li key={`${n.at}-${n.title}`} title={n.body} className="flex flex-col gap-0.5 px-2 py-1">
              <span className="flex gap-1.5">
                <span className="line-clamp-1 flex-1 font-medium">{n.title}</span>
                <span className="font-mono text-muted-foreground">{formatTimeAgo(n.at * 1000)}</span>
              </span>
              <span className="line-clamp-2 text-muted-foreground">{n.body}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const sectorMoves: WidgetModule<Record<string, never>> = {
  type: "sector-moves",
  title: "Sector moves",
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 5, h: 8 },
  minSize: { w: 3, h: 5 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Largest CoinGecko categories, tinted by 24h market-cap change, plus CoinGecko insights.</p>,
  View,
};

export default sectorMoves;
