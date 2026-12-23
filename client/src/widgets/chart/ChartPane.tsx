import { useEffect, useRef, useState, type RefObject } from "react";
import { Vela, type CrosshairEvent, type IndicatorHandle } from "@luxalgo/vela";
import { formatNumber } from "@/lib/format";
import type { Market, MarketRef } from "@/model";
import { useWidgetLink } from "@/store/boards";
import { useMarket } from "@/store/market";
import { useSubs } from "@/data/connect";
import { NEG, MUTED, POS, UP } from "./colors";
import { PriceMenu, type PricePick } from "./PriceMenu";
import { ChartAlerts } from "./ChartAlerts";
import { ChartOrders } from "./ChartOrders";
import { OhlcLegend } from "./OhlcLegend";
import { snapToTick } from "./orderLines";
import { ticksClearOf } from "./axisTicks";
import { publishPriceView } from "./labelSlots";
import { HISTORY_BARS, PROVIDER, deeperBars, deskProvider, loadedHistory, toSymbol } from "./provider";
import { feedOf, timeframeMs } from "./timeframes";
import { useDrawingPersistence, type SavedDrawings } from "./drawings";
import { DEFAULT_SCALE, type ChartConfig, type ChartType, type ConfigPatch } from "./chartConfig";
import { chartIndicators } from "./indicators";
import { BottomBar } from "./bottomBar/BottomBar";
import { presetWindow, type RangePreset } from "./bottomBar/ranges";
import { DesignerBar } from "./designer/DesignerBar";
import { useDesigner } from "./designer/useDesigner";

// Greys = index.css tokens (panel, line, muted).
// Candles = pos/neg tokens; line series = up (white accent).
const LINE = "#353637";
const FONT = '"Figtree Variable", system-ui, sans-serif';
const THEME = { background: "#212223", textColor: MUTED, gridColor: LINE, borderColor: LINE, upColor: POS, downColor: NEG, fontFamily: FONT };
const RENDER_CONFIG = {
  layout: { fontFamily: FONT, fontSize: 11 },
  grid: { vertLines: { visible: true, color: LINE }, horzLines: { visible: true, color: LINE } },
  crosshair: { style: "dashed", color: "#4a4b4d", width: 1 },
  candles: { wickUpColor: POS, wickDownColor: NEG, borderVisible: true, borderUpColor: POS, borderDownColor: NEG },
  line: { color: UP, width: 2 },
  // ponytail: top margin is % of pane height (Vela's unit), so the OHLC legend band holds for panes ≥ ~200px; size it from a ResizeObserver if tiny charts collide
  margins: { top: 15 },
};
/** Axis in the user's zone, matching the bottom-bar clock. */
const LOCAL_TZ = Intl.DateTimeFormat().resolvedOptions().timeZone;

// Vela internals: push the top pane's indicator legend below the OHLC legend; shrink and soften the
// Vela attribution mark (license allows restyling, not hiding; hover restores it) and shift it right
// of the volume pane's "Volume" legend so a short pane doesn't stack them.
const CHART_CONTAINER =
  "h-full w-full [&_[data-vela-pane-at-top]]:mt-6 [&_.vela-attribution]:translate-x-16! [&_.vela-attribution]:opacity-40! [&_.vela-attribution:hover]:opacity-100! [&_.vela-attribution_svg]:h-3.5!";
// Host order lines are not user drawings: no style/lock/delete popup while one is selected.
const HIDE_DRAWING_POPUP = "[&_.vela-dpop]:hidden!";
const NO_DRAWINGS: SavedDrawings = {};
const LEGEND_INSET_PX = 10;

type Props = { id: string; config: ChartConfig; market: Market; marketRef: MarketRef; update: (patch: ConfigPatch) => void };

export function ChartPane({ id, config, market, marketRef, update }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const pointer = useRef({ x: 0, y: 0, width: 0 });
  /** price-pane value under the crosshair; null off the plot or over a study pane */
  const crosshairPrice = useRef<number | null>(null);
  const [chart, setChart] = useState<Vela | null>(null);
  const [pricePick, setPricePick] = useState<PricePick | null>(null);
  const link = useWidgetLink(id);
  const gutter = useToolbarGutter(containerRef);

  const isPrediction = market.kind === "prediction";
  const priceStyle: ChartType = isPrediction ? "line" : config.chartType;
  const symbol = toSymbol(market.id);
  const feed = feedOf(config.timeframe, market.venue);
  useSubs(feed ? [{ type: "candles", venue: market.venue, symbol: market.symbol, interval: feed.interval }] : []);
  const ratio = feed?.ratio ?? 1;
  const indicatorKey = config.indicators.join(",");
  const scale = config.scale ?? DEFAULT_SCALE;
  const predictionRef = useRef(isPrediction);
  const initial = useRef({ symbol, timeframe: config.timeframe, priceStyle, volume: config.volume && !isPrediction });

  const hostLineSelected = useDrawingPersistence(chart, config.drawings ?? NO_DRAWINGS, (drawings) => update({ drawings }));
  const designer = useDesigner(chart, id, market, containerRef);

  useEffect(() => {
    predictionRef.current = isPrediction;
  }, [isPrediction]);

  useEffect(() => {
    if (!chart || (chart.market.symbol === symbol && chart.market.timeframe === config.timeframe)) return;
    // a new series starts shallow again; panning back deepens it (below)
    void chart.setMarket({ symbol, timeframe: config.timeframe, bars: HISTORY_BARS });
  }, [chart, symbol, config.timeframe]);

  // Panning to the oldest loaded bar loads more (Vela has no paging: reload deeper, keep the view).
  useEffect(() => {
    const barMs = timeframeMs(config.timeframe);
    if (!chart || !barMs) return;
    let busy = false;
    return chart.on("viewport:changed", (view) => {
      if (busy) return;
      const bars = deeperBars(view, loadedHistory(market.id, config.timeframe), barMs, Date.now(), ratio);
      if (bars === null) return;
      busy = true;
      const keep = chart.getVisibleRange();
      void chart
        .setMarket({ bars })
        .then(() => keep && chart.setVisibleRange(keep))
        .finally(() => (busy = false));
    });
  }, [chart, market.id, config.timeframe, ratio]);

  useEffect(() => {
    chart?.renderer.set("priceStyle", priceStyle);
  }, [chart, priceStyle]);

  useEffect(() => {
    chart?.renderer.set({ scaleMode: scale.percent ? "percent" : "price", logScale: scale.log });
  }, [chart, scale.percent, scale.log]);

  // Predictions have no volume source (crates/model sends 0) → pane always hidden
  const showVolume = config.volume && !isPrediction;
  useEffect(() => {
    if (!chart) return;
    const volume = chart.indicators().find((h) => h.nativeType === "volume");
    if (!showVolume) return volume?.remove();
    moveToOwnPane(chart, volume ?? chart.addNativeIndicator("volume"));
  }, [chart, showVolume]);

  // Vela recomputes ticks only on range/height changes, so re-set the filter as the last price moves (store subscription: no re-render).
  useEffect(() => {
    if (!chart) return;
    const lastOf = (s: ReturnType<typeof useMarket.getState>) => s.tickers[market.id]?.last;
    const apply = (last?: number) => chart.renderer.set("priceAxisTicks", last === undefined ? null : ticksClearOf(last, (view) => publishPriceView(chart, view)));
    apply(lastOf(useMarket.getState()));
    return useMarket.subscribe((s, prev) => {
      if (lastOf(s) !== lastOf(prev)) apply(lastOf(s));
    });
  }, [chart, market.id]);

  useEffect(() => {
    if (!chart) return;
    const ids = indicatorKey.split(",");
    const handles = chartIndicators(ids).map((i) => chart.addNativeIndicator(i.type, { inputs: i.inputs }));
    return () => handles.forEach((h) => h.remove());
  }, [chart, indicatorKey]);

  // Declared last so unmount destroys the chart after the effects above clean up.
  useEffect(() => {
    const c = new Vela(containerRef.current!, {
      ...initial.current,
      live: true,
      bars: HISTORY_BARS,
      theme: THEME,
      upColor: POS,
      downColor: NEG,
      formatters: {
        price: (v, ctx) => (ctx.mode === "price" && predictionRef.current ? `${formatNumber(v, v % 1 === 0 ? 0 : 1)}%` : ctx.fallback()),
      },
    });
    void c.data.registerProvider(PROVIDER, deskProvider);
    const offMove = c.renderer.onCrosshairMove((e: CrosshairEvent) => {
      crosshairPrice.current = e.paneKind === "study" ? null : e.price;
    });
    let alive = true;
    void c.ready().then(() => {
      if (!alive) return;
      c.renderer.set({ countdown: false, indicatorValues: false, timezone: LOCAL_TZ });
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

  const applyRange = (preset: RangePreset) => {
    if (!chart) return;
    void chart.setMarket({ timeframe: preset.timeframe, visibleRange: presetWindow(preset, Date.now()), force: true });
    if (preset.timeframe !== config.timeframe) update({ timeframe: preset.timeframe });
  };

  const trackPointer = (e: React.PointerEvent<HTMLDivElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    pointer.current = { x: e.clientX - rect.left, y: e.clientY - rect.top, width: rect.width };
  };

  // Portalled menus bubble React events here too: only the plot itself opens the menu.
  const openPriceMenu = (e: React.MouseEvent<HTMLDivElement>) => {
    const price = crosshairPrice.current;
    if (isPrediction || price === null || !containerRef.current?.contains(e.target as Node)) return;
    e.preventDefault();
    const rect = e.currentTarget.getBoundingClientRect();
    const last = useMarket.getState().tickers[market.id]?.last;
    setPricePick({ at: { x: e.clientX - rect.left, y: e.clientY - rect.top }, price: snapToTick(price, market), last });
  };

  return (
    <>
      <div className="relative min-h-0 flex-1" onPointerMove={trackPointer} onContextMenu={openPriceMenu}>
        <div ref={containerRef} className={hostLineSelected ? `${CHART_CONTAINER} ${HIDE_DRAWING_POPUP}` : CHART_CONTAINER} />
        <OhlcLegend chart={chart} left={gutter + LEGEND_INSET_PX} />
        {market.kind === "perp" && <ChartOrders chart={chart} market={market} merged={marketRef.venue === "merged"} zones={config.zones ?? false} pointer={pointer} />}
        {!isPrediction && <ChartAlerts chart={chart} market={market} pointer={pointer} />}
        <DesignerBar draft={designer.draft} hint={designer.hint} price={designer.price} onSend={designer.send} onDiscard={designer.discard} />
        <PriceMenu pick={pricePick} market={market} marketRef={marketRef} link={link} onClose={() => setPricePick(null)} />
      </div>
      <BottomBar chart={chart} scale={scale} onScale={(next) => update({ scale: next })} onRange={applyRange} />
    </>
  );
}

/** Volume in its own pane, so its legend row labels the bars instead of sitting over the candles. */
function moveToOwnPane(chart: Vela, indicator: IndicatorHandle) {
  const pane = chart.panes.list().find((p) => p.indicators.some((i) => i.id === indicator.id));
  if (pane?.kind === "price") indicator.moveTo({ newPane: true });
}

/** Width of Vela's drawings toolbar (docked 44px, collapsed 16px), published as `--vela-toolbar-gutter` on the mount. */
function useToolbarGutter(container: RefObject<HTMLDivElement | null>) {
  const [gutter, setGutter] = useState(0);
  useEffect(() => {
    const el = container.current;
    if (!el) return;
    const read = () => setGutter(Number.parseFloat(el.style.getPropertyValue("--vela-toolbar-gutter")) || 0);
    read();
    const observer = new MutationObserver(read);
    observer.observe(el, { attributes: true, attributeFilter: ["style"] });
    return () => observer.disconnect();
  }, [container]);
  return gutter;
}
