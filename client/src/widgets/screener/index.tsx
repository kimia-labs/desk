import { useSampledTickers } from "@/store/useSampledTickers";
import { useState } from "react";
import { IconArrowDown, IconArrowUp, IconChartTreemap, IconList } from "@tabler/icons-react";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { ChangeText, CoinIcon, VenueLogo } from "@/components/market";
import { formatCompactUsd, formatNumber, formatPct } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type MarketRef, type Venue } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { useBoards, useWidgetLink } from "@/store/boards";
import { useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { Heatmap } from "./Heatmap";
import { screen, type SortKey } from "./rows";
import { SpotTable } from "./spot";

type Tab = "perp" | "spot";
type Config = { sort: SortKey; desc: boolean; venue: Venue | "all"; tab?: Tab; view?: "list" | "heatmap"; sectors?: boolean };

const PERP_VENUES: Venue[] = ["pacifica", "phoenix", "hyperliquid"];
const COLS: { key: SortKey; label: string }[] = [
  { key: "symbol", label: "Market" },
  { key: "last", label: "Price" },
  { key: "change24h", label: "24h" },
  { key: "volume24h", label: "Volume" },
  { key: "openInterestUsd", label: "OI" },
  { key: "fundingLong", label: "Funding APR" },
];
const num = "w-[12ch] px-2 text-right tabular-nums";

function View({ id, config }: { id: string; config: Config }) {
  const link = useWidgetLink(id);
  const [query, setQuery] = useState("");
  const all = useMarket((s) => s.markets);
  const tickers = useSampledTickers();
  const spot = config.tab === "spot";
  const markets = spot ? [] : all.filter((m) => m.kind === "perp" && (config.venue === "all" || m.venue === config.venue));
  useSubs(markets.map(tickerSub));

  const save = (patch: Partial<Config>) => useBoards.getState().updateWidget(id, { config: { ...config, ...patch } });
  const sortBy = (key: SortKey) => save(key === config.sort ? { desc: !config.desc } : { sort: key, desc: key !== "symbol" });
  const select = (ref: MarketRef) => link !== "none" && useBoards.getState().setLinkMarket(link, ref);
  const rows = screen(
    markets.map((m) => ({ market: m, ticker: tickers[m.id] })),
    query,
    config.sort,
    config.desc,
  );

  return (
    <div className="flex h-full flex-col">
      <div className="flex shrink-0 items-center gap-2 px-3 pt-2 pb-1">
        <ToggleGroup type="single" size="sm" variant="outline" value={spot ? "spot" : "perp"} onValueChange={(v) => v && save({ tab: v as Tab })} aria-label="Market type">
          <ToggleGroupItem value="perp">Perps</ToggleGroupItem>
          <ToggleGroupItem value="spot">Spot</ToggleGroupItem>
        </ToggleGroup>
        <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter coin" aria-label="Filter markets" className="h-7 text-[12px]" />
        {!spot && (
          <ToggleGroup type="single" size="sm" variant="outline" value={config.venue} onValueChange={(v) => v && save({ venue: v as Config["venue"] })}>
            <ToggleGroupItem value="all">All</ToggleGroupItem>
            {PERP_VENUES.map((v) => (
              <ToggleGroupItem key={v} value={v} aria-label={VENUE_LABEL[v]}>
                <VenueLogo venue={v} size={12} />
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
        {!spot && (
          <ToggleGroup type="single" size="sm" variant="outline" value={config.view ?? "list"} onValueChange={(v) => v && save({ view: v as Config["view"] })} aria-label="View">
            <ToggleGroupItem value="list" aria-label="List" title="List">
              <IconList aria-hidden />
            </ToggleGroupItem>
            <ToggleGroupItem value="heatmap" aria-label="Heatmap" title="Heatmap">
              <IconChartTreemap aria-hidden />
            </ToggleGroupItem>
          </ToggleGroup>
        )}
      </div>
      {spot ? (
        <SpotTable query={query} />
      ) : (
        <FeedGate venues={config.venue === "all" ? PERP_VENUES : [config.venue]} partial>
          {rows.length === 0 ? (
            <WidgetEmpty message="No markets match." />
          ) : config.view === "heatmap" ? (
            <Heatmap rows={rows} grouped={config.sectors ?? false} onGroup={(sectors) => save({ sectors })} onSelect={link === "none" ? undefined : select} />
          ) : (
            <div className="h-full overflow-auto">
              <table className="w-full text-[12px]">
                <thead className="sticky top-0 border-b border-line bg-panel">
                  <tr>
                    {COLS.map((c) => (
                      <th
                        key={c.key}
                        aria-sort={c.key === config.sort ? (config.desc ? "descending" : "ascending") : undefined}
                        className={cn("px-2 py-1.5 font-normal text-muted-foreground", c.key === "symbol" ? "text-left" : "text-right")}
                      >
                        <button type="button" onClick={() => sortBy(c.key)} className="inline-flex items-center gap-0.5 hover:text-foreground">
                          {c.label}
                          {c.key === config.sort && (config.desc ? <IconArrowDown className="h-3 w-3" aria-hidden /> : <IconArrowUp className="h-3 w-3" aria-hidden />)}
                        </button>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {rows.map(({ market: m, ticker: t }) => (
                    <tr key={m.id} className="h-[var(--row-h)] hover:bg-panel-2">
                      <td className="px-2">
                        <button
                          type="button"
                          disabled={link === "none"}
                          onClick={() => select(m)}
                          aria-label={`Show ${m.name} on ${VENUE_LABEL[m.venue]} in link group`}
                          className="inline-flex items-center gap-1.5 font-medium enabled:hover:underline"
                        >
                          <CoinIcon symbol={m.symbol} size={16} /> {m.symbol} <VenueLogo venue={m.venue} size={12} />
                        </button>
                      </td>
                      <td className={num}>{t ? formatNumber(t.last, m.decimals) : "—"}</td>
                      <td className={num}>{t ? <ChangeText value={t.change24h} /> : "—"}</td>
                      <td className={num}>{t?.volume24h === undefined ? "—" : formatCompactUsd(t.volume24h)}</td>
                      <td className={num}>{t?.openInterestUsd === undefined ? "—" : formatCompactUsd(t.openInterestUsd)}</td>
                      <td className={num}>{t?.fundingLong === undefined ? "—" : formatPct(t.fundingLong * 24 * 365)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </FeedGate>
      )}
    </div>
  );
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Perps: click a header to sort, or switch to the heatmap; with a link group, click a market to drive it. Spot: top Solana pools by 24h volume.</p>;
}

const screener: WidgetModule<Config> = {
  type: "screener",
  title: "Screener",
  defaultConfig: { sort: "volume24h", desc: true, venue: "all", tab: "perp" },
  defaultSize: { w: 6, h: 10 },
  minSize: { w: 4, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
};

export default screener;
