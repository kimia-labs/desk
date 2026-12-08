import { useEffect, useRef, useState } from "react";
import { Vela, type CrosshairEvent } from "@luxalgo/vela";
import { IconChartCandle, IconChartLine, IconChevronDown } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { formatCents, formatCompactUsd, formatNumber, formatUsd } from "@/lib/format";
import type { Market, MarketRef } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useBoards, useWidgetLink } from "@/store/boards";
import { findMarket, useMarket } from "@/store/market";
import { LastPrice, MarketStats } from "@/widgets/market-header/MarketStats";
import type { WidgetModule } from "@/widgets/types";
import { tickerSub, useSubs } from "@/data/connect";
import { NEG, NEUTRAL_400, POS, UP } from "./colors";
import { LimitMenu, type LimitPick } from "./LimitMenu";
import { ChartOrders } from "./ChartOrders";
import { snapToTick } from "./orderLines";
import { PROVIDER, deskProvider, toInterval, toSymbol } from "./provider";

type ChartType = "candles" | "line";
type Config = { market?: MarketRef; timeframe: string; chartType: ChartType; volume: boolean; indicators: string[] };

const TIMEFRAMES = [
  { value: "1", label: "1m" },
  { value: "5", label: "5m" },
  { value: "15", label: "15m" },
  { value: "60", label: "1h" },
  { value: "240", label: "4h" },
  { value: "D", label: "1D" },
];

const INDICATORS = [
  { id: "ema20", label: "EMA 20", type: "moving-average", inputs: { maType: "EMA", length: 20 } },
  { id: "sma50", label: "SMA 50", type: "moving-average", inputs: { maType: "SMA", length: 50 } },
  { id: "bollinger", label: "Bollinger Bands", type: "bollinger-bands" },
  { id: "vwap", label: "VWAP", type: "vwap" },
  { id: "rsi", label: "RSI", type: "rsi" },
  { id: "macd", label: "MACD", type: "macd" },
];

// Greys = Tailwind neutral (panel 800, line 700, muted 400, crosshair 500).
// Candles = pos/neg tokens; line series = up (accent blue).
const LINE = "#404040";
const FONT = '"Manrope Variable", system-ui, sans-serif';
const THEME = { background: "#262626", textColor: NEUTRAL_400, gridColor: LINE, borderColor: LINE, upColor: POS, downColor: NEG, fontFamily: FONT };
const RENDER_CONFIG = {
  layout: { fontFamily: FONT, fontSize: 11 },
  grid: { vertLines: { visible: true, color: LINE }, horzLines: { visible: true, color: LINE } },
  crosshair: { style: "dashed", color: "#737373", width: 1 },
  candles: { wickUpColor: POS, wickDownColor: NEG, borderVisible: true, borderUpColor: POS, borderDownColor: NEG },
  line: { color: UP, width: 2 },
};

// Vela internals: push the top pane's indicator legend below the market strip; hide the
// drawing popup (host lines are not user drawings, so no style/lock/delete toolbar on click).
const CHART_CONTAINER = "h-full w-full [&_[data-vela-pane-at-top]]:mt-6 [&_.vela-dpop]:hidden!";

const TOOLTIP_WIDTH = 168;
const dateTime = new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeStyle: "short", hour12: false });
const dateOnly = new Intl.DateTimeFormat("en-US", { dateStyle: "medium", timeZone: "UTC" });

type Hover = { time: number; close: number; volume?: number; x: number; y: number; flip: boolean };

function View({ id, config, market: ref }: { id: string; config: Config; market: MarketRef }) {
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  return (
    <FeedGate venues={[market.venue]}>
      <ChartBody id={id} config={config} market={market} marketRef={ref} />
    </FeedGate>
  );
}

function ChartBody({ id, config, market, marketRef }: { id: string; config: Config; market: Market; marketRef: MarketRef }) {
  const containerRef = useRef<HTMLDivElement>(null);
  const pointer = useRef({ x: 0, y: 0, width: 0 });
  /** price-pane value under the crosshair; null off the plot or over a study pane */
  const crosshairPrice = useRef<number | null>(null);
  const [chart, setChart] = useState<Vela | null>(null);
  const [hover, setHover] = useState<Hover | null>(null);
  const [limitPick, setLimitPick] = useState<LimitPick | null>(null);
  const link = useWidgetLink(id);

  const isPrediction = market.kind === "prediction";
  const priceStyle: ChartType = isPrediction ? "line" : config.chartType;
  const symbol = toSymbol(market.id);
  const interval = toInterval(config.timeframe);
  useSubs(interval ? [{ type: "candles", venue: market.venue, symbol: market.symbol, interval }] : []);
  const indicatorKey = config.indicators.join(",");
  const predictionRef = useRef(isPrediction);
  const initial = useRef({ symbol, timeframe: config.timeframe, priceStyle, volume: config.volume && !isPrediction });

  const update = (patch: Partial<Config>) => useBoards.getState().updateWidget(id, { config: { ...config, ...patch } });

  useEffect(() => {
    predictionRef.current = isPrediction;
  }, [isPrediction]);

  useEffect(() => {
    if (!chart || (chart.market.symbol === symbol && chart.market.timeframe === config.timeframe)) return;
    void chart.setMarket({ symbol, timeframe: config.timeframe });
  }, [chart, symbol, config.timeframe]);

  useEffect(() => {
    chart?.renderer.set("priceStyle", priceStyle);
  }, [chart, priceStyle]);

  // Predictions have no volume source (crates/model sends 0) → pane always hidden
  const showVolume = config.volume && !isPrediction;
  useEffect(() => {
    if (!chart || chart.presentNativeIndicators().includes("volume") === showVolume) return;
    if (showVolume) chart.addNativeIndicator("volume");
    else chart.indicators().find((h) => h.nativeType === "volume")?.remove();
  }, [chart, showVolume]);

  useEffect(() => {
    if (!chart) return;
    const ids = indicatorKey.split(",");
    const handles = INDICATORS.filter((i) => ids.includes(i.id)).map((i) => chart.addNativeIndicator(i.type, { inputs: i.inputs }));
    return () => handles.forEach((h) => h.remove());
  }, [chart, indicatorKey]);

  // Declared last so unmount destroys the chart after the effects above clean up.
  useEffect(() => {
    const c = new Vela(containerRef.current!, {
      ...initial.current,
      live: true,
      bars: 500,
      theme: THEME,
      upColor: POS,
      downColor: NEG,
      drawings: false,
      formatters: {
        price: (v, ctx) => (ctx.mode === "price" && predictionRef.current ? `${formatNumber(v, v % 1 === 0 ? 0 : 1)}%` : ctx.fallback()),
      },
    });
    void c.data.registerProvider(PROVIDER, deskProvider);
    const onMove = (e: CrosshairEvent) => {
      crosshairPrice.current = e.paneKind === "study" ? null : e.price;
      if (!e.ohlc) return setHover(null);
      const { x, y, width } = pointer.current;
      setHover({ time: e.ohlc.time, close: e.ohlc.close, volume: e.ohlc.volume, x, y, flip: x + TOOLTIP_WIDTH + 16 > width });
    };
    const offMove = c.renderer.onCrosshairMove(onMove);
    let alive = true;
    void c.ready().then(() => {
      if (!alive) return;
      c.renderer.set({ countdown: false, indicatorValues: false });
      c.renderer.applyConfig(RENDER_CONFIG);
      setChart(c);
    });
    return () => {
      alive = false;
      offMove();
      c.destroy();
      setChart(null);
    };
  }, []);

  const trackPointer = (e: React.PointerEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    pointer.current = { x: e.clientX - rect.left, y: e.clientY - rect.top, width: rect.width };
  };

  // Portalled menus bubble React events here too: only the plot itself opens the menu.
  const openLimitMenu = (e: React.MouseEvent<HTMLDivElement>) => {
    const price = crosshairPrice.current;
    if (isPrediction || price === null || !containerRef.current?.contains(e.target as Node)) return;
    e.preventDefault();
    const rect = e.currentTarget.getBoundingClientRect();
    const last = useMarket.getState().tickers[market.id]?.last;
    setLimitPick({ at: { x: e.clientX - rect.left, y: e.clientY - rect.top }, price: snapToTick(price, market), last });
  };

  const formatPrice = (v: number) => (isPrediction ? formatCents(v / 100) : formatUsd(v, market.decimals));
  const formatTime = (t: number) => (config.timeframe === "D" ? dateOnly : dateTime).format(t);

  return (
    <div className="flex h-full flex-col">
      <div className="flex h-9 shrink-0 items-center gap-1 overflow-x-auto px-2">
        <ToggleGroup
          type="single"
          size="sm"
          spacing={0}
          value={config.timeframe}
          onValueChange={(v) => v && update({ timeframe: v })}
          aria-label="Timeframe"
        >
          {TIMEFRAMES.map((t) => (
            <ToggleGroupItem key={t.value} value={t.value} className="h-6 min-w-0 rounded-chip px-2 text-[11px]">
              {t.label}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>

        {!isPrediction && (
          <ToggleGroup
            type="single"
            size="sm"
            spacing={0}
            value={config.chartType}
            onValueChange={(v) => v && update({ chartType: v as ChartType })}
            aria-label="Chart type"
          >
            <ToggleGroupItem value="candles" aria-label="Candles" className="h-6 min-w-0 rounded-chip px-2">
              <IconChartCandle aria-hidden />
            </ToggleGroupItem>
            <ToggleGroupItem value="line" aria-label="Line" className="h-6 min-w-0 rounded-chip px-2">
              <IconChartLine aria-hidden />
            </ToggleGroupItem>
          </ToggleGroup>
        )}

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="xs" className="rounded-chip text-[11px]">
              Indicators{config.indicators.length > 0 && ` · ${config.indicators.length}`}
              <IconChevronDown aria-hidden />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            {INDICATORS.map((i) => (
              <DropdownMenuCheckboxItem
                key={i.id}
                checked={config.indicators.includes(i.id)}
                onSelect={(e) => e.preventDefault()}
                onCheckedChange={(on) =>
                  update({ indicators: on ? [...config.indicators, i.id] : config.indicators.filter((x) => x !== i.id) })
                }
              >
                {i.label}
              </DropdownMenuCheckboxItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      </div>

      <div
        className="relative min-h-0 flex-1"
        onPointerMove={trackPointer}
        onPointerLeave={() => setHover(null)}
        onContextMenu={openLimitMenu}
      >
        <div ref={containerRef} className={CHART_CONTAINER} />
        <MarketStrip market={market} />
        {market.kind === "perp" && (
          <ChartOrders chart={chart} market={market} merged={marketRef.venue === "merged"} pointer={pointer} />
        )}
        <LimitMenu pick={limitPick} market={market} marketRef={marketRef} link={link} onClose={() => setLimitPick(null)} />
        {hover && (
          <div
            className="pointer-events-none absolute z-10 flex flex-col gap-1 rounded-tooltip bg-popover/90 p-3 text-[12px] shadow-xl backdrop-blur"
            style={{ width: TOOLTIP_WIDTH, top: hover.y + 16, left: hover.flip ? hover.x - TOOLTIP_WIDTH - 16 : hover.x + 16 }}
          >
            <span className="text-muted-foreground">{formatTime(hover.time)}</span>
            <TooltipRow label={isPrediction ? "Yes" : "Price"} value={formatPrice(hover.close)} />
            {hover.volume !== undefined && <TooltipRow label="Vol" value={formatCompactUsd(hover.volume)} />}
          </div>
        )}
      </div>
    </div>
  );
}

/** C0: market stats as a legend line over the plot; only the values take the pointer (tooltips). */
function MarketStrip({ market }: { market: Market }) {
  useSubs([tickerSub(market)]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  if (!ticker) return null;
  return (
    <div className="pointer-events-none absolute top-2 left-2.5 z-10 flex max-w-[calc(100%-5rem)] flex-wrap items-baseline gap-x-3 gap-y-0.5 rounded-control bg-panel/70 px-2 py-0.5 text-[11px] backdrop-blur-sm in-data-[density=compact]:text-[10px]">
      <LastPrice market={market} ticker={ticker} className="font-semibold" />
      <MarketStats market={market} ticker={ticker} variant="strip" />
    </div>
  );
}

function TooltipRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between gap-3">
      <span className="text-muted-foreground">{label}</span>
      <span className="font-mono font-medium">{value}</span>
    </div>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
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
    </div>
  );
}

const chart: WidgetModule<Config> = {
  type: "chart",
  title: "Chart",
  defaultConfig: { timeframe: "60", chartType: "candles", volume: true, indicators: [] },
  defaultSize: { w: 8, h: 12 },
  minSize: { w: 4, h: 8 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
};

export default chart;
