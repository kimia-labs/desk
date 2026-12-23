import { isToken } from "@/lib/venueSpot";
import { useRef, useState } from "react";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import type { Market, MarketRef } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useResolvedMarket } from "@/board/marketPicker/useResolvedMarket";
import { useBoards } from "@/store/boards";
import type { WidgetModule } from "@/widgets/types";
import { ChartPane } from "./ChartPane";
import { DEFAULT_BOOK, TIMEFRAMES, timeframeFor, timeframesFor, type ChartConfig, type ChartType, type ConfigPatch } from "./chartConfig";
import { BookPanel } from "./bookPanel/BookPanel";
import { FundingTab } from "./funding/FundingTab";
import { MarketHeaderRow } from "./header/MarketHeaderRow";
import { ChartToolbar, type ChartTab } from "./toolbar/ChartToolbar";
import { useFullscreen, type Fullscreen } from "./toolbar/useFullscreen";

/** The header row is the widget's title bar (`ownsHeader`), so it renders through every body state and into fullscreen. */
function View({ id, config, market: ref }: { id: string; config: ChartConfig; market: MarketRef }) {
  const rootRef = useRef<HTMLDivElement>(null);
  const fullscreen = useFullscreen(rootRef);
  const market = useResolvedMarket(ref);
  return (
    <div ref={rootRef} className="flex h-full flex-col bg-panel">
      <MarketHeaderRow market={market} marketRef={ref} />
      <div className="min-h-0 flex-1">
        {market ? (
          <FeedGate venues={[market.venue]}>
            <ChartLayout id={id} config={config} market={market} marketRef={ref} fullscreen={fullscreen} />
          </FeedGate>
        ) : (
          <WidgetEmpty message="Market not found." />
        )}
      </div>
    </div>
  );
}

type LayoutProps = { id: string; config: ChartConfig; market: Market; marketRef: MarketRef; fullscreen: Fullscreen };

/** Toolbar, Chart | Funding, optional order book on the right. */
function ChartLayout({ id, config: saved, market, marketRef, fullscreen }: LayoutProps) {
  const [tab, setTab] = useState<ChartTab>("chart");
  const isPerp = market.kind === "perp";
  const shownTab = isPerp ? tab : "chart";
  const config = { ...saved, timeframe: timeframeFor(saved.timeframe, isToken(market) ? "spot" : "perp") };
  const update = (patch: ConfigPatch) => useBoards.getState().updateWidget(id, { config: { ...saved, ...patch } });

  return (
    <div className="flex h-full">
      <div className="flex min-w-0 flex-1 flex-col">
        <ChartToolbar
          config={config}
          update={update}
          tab={shownTab}
          onTab={setTab}
          isPerp={isPerp}
          timeframes={timeframesFor(isToken(market) ? "spot" : "perp")}
          fullscreen={fullscreen}
        />
        {/* hidden, not unmounted: switching tabs keeps the chart's view and drawings session */}
        <div className={cn("flex min-h-0 flex-1 flex-col", shownTab !== "chart" && "hidden")}>
          <ChartPane id={id} config={config} market={market} marketRef={marketRef} update={update} />
        </div>
        {shownTab === "funding" && (
          <div className="min-h-0 flex-1">
            <FundingTab market={market} />
          </div>
        )}
      </div>
      {isPerp && config.bookPanel && (
        <BookPanel id={id} market={market} marketRef={marketRef} prefs={config.book ?? DEFAULT_BOOK} onPrefs={(book) => update({ book })} />
      )}
    </div>
  );
}

function Settings({ config, onChange }: { config: ChartConfig; onChange: (c: ChartConfig) => void }) {
  return (
    <div className="flex flex-col gap-3 text-[12px]">
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor="chart-timeframe">Timeframe</Label>
        <Select value={config.timeframe} onValueChange={(timeframe) => onChange({ ...config, timeframe })}>
          <SelectTrigger id="chart-timeframe" size="sm" className="w-24">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {TIMEFRAMES.map((t) => (
              <SelectItem key={t.value} value={t.value}>
                {t.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor="chart-type">Chart type</Label>
        <Select value={config.chartType} onValueChange={(chartType) => onChange({ ...config, chartType: chartType as ChartType })}>
          <SelectTrigger id="chart-type" size="sm" className="w-24">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="candles">Candles</SelectItem>
            <SelectItem value="line">Line</SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor="chart-volume">Volume</Label>
        <Switch id="chart-volume" checked={config.volume} onCheckedChange={(volume) => onChange({ ...config, volume })} />
      </div>
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor="chart-book">Order book panel</Label>
        <Switch id="chart-book" checked={config.bookPanel ?? false} onCheckedChange={(bookPanel) => onChange({ ...config, bookPanel })} />
      </div>
    </div>
  );
}

const chart: WidgetModule<ChartConfig> = {
  type: "chart",
  title: "Chart",
  defaultConfig: { timeframe: "60", chartType: "candles", volume: true, indicators: [] },
  defaultSize: { w: 8, h: 12 },
  minSize: { w: 4, h: 8 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  ownsHeader: true,
};

export default chart;
