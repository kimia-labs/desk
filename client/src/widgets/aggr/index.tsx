import { useEffect, useState } from "react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { formatCompactUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import type { Market, MarketRef, Trade } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useSubs } from "@/data/connect";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { appendHistory, bucketTrades, type Bar } from "./buckets";

type BucketMs = 1000 | 5000 | 15000 | 60000;
type Config = { market?: MarketRef; bucketMs: BucketMs };

const BUCKETS: { ms: BucketMs; label: string }[] = [
  { ms: 1000, label: "1s" },
  { ms: 5000, label: "5s" },
  { ms: 15000, label: "15s" },
  { ms: 60000, label: "1m" },
];
const BAR_COUNT = 60;
/** enough for the coarsest bucket, so switching buckets keeps history */
const HISTORY_MS = 60000 * BAR_COUNT;
// ponytail: whole history re-bucketed each render; index by time if busy markets lag
const MAX_TRADES = 50_000;
/** chart drawn in a 0–100 tall viewBox; top margin keeps the delta line off the edge */
const CHART_TOP = 5;

function View({ config, market: ref }: { config: Config; market: MarketRef }) {
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  return (
    <FeedGate venues={[market.venue]}>
      <Aggr key={market.id} market={market} bucketMs={config.bucketMs} />
    </FeedGate>
  );
}

/** The store keeps only the latest trades; this widget accumulates its own window. */
function useTradeHistory(market: Market) {
  useSubs([{ type: "trades", venue: market.venue, symbol: market.symbol }]);
  const latest = useMarket((s) => s.trades[market.id]);
  const [history, setHistory] = useState<Trade[]>([]);
  useEffect(() => {
    if (latest) setHistory((h) => appendHistory(h, latest, Date.now() - HISTORY_MS, MAX_TRADES));
  }, [latest]);
  return history;
}

function Aggr({ market, bucketMs }: { market: Market; bucketMs: BucketMs }) {
  const history = useTradeHistory(market);
  const now = useNow();
  if (!history.length) return <WidgetEmpty message="Waiting for trades." />;

  const bars = bucketTrades(history, bucketMs, BAR_COUNT, now);
  const buy = bars.reduce((sum, b) => sum + b.buy, 0);
  const sell = bars.reduce((sum, b) => sum + b.sell, 0);
  const time = (ms: number) => new Date(ms).toLocaleTimeString("en-GB", { hour12: false });

  return (
    <div className="flex h-full flex-col gap-2 p-3 text-[11px]">
      <div className="flex flex-wrap gap-x-3 font-mono tabular-nums">
        <span className="text-pos">Buy {formatCompactUsd(buy)}</span>
        <span className="text-neg">Sell {formatCompactUsd(sell)}</span>
        <span className={buy >= sell ? "text-pos" : "text-neg"}>Δ {formatCompactUsd(buy - sell)}</span>
      </div>
      <Chart bars={bars} />
      <div className="flex justify-between font-mono text-muted-foreground tabular-nums">
        <span>{time(bars[0].start)}</span>
        <span>{time(now)}</span>
      </div>
    </div>
  );
}

function Chart({ bars }: { bars: Bar[] }) {
  const maxVolume = Math.max(...bars.map((b) => b.buy + b.sell)) || 1;
  const height = (v: number) => (v / maxVolume) * (100 - CHART_TOP);
  const deltas = bars.map((b) => b.cumDelta);
  const lo = Math.min(0, ...deltas);
  const span = Math.max(0, ...deltas) - lo || 1;
  const deltaY = (d: number) => 100 - ((d - lo) / span) * (100 - CHART_TOP);
  const deltaLine = bars.map((b, i) => `${i + 0.5},${deltaY(b.cumDelta)}`).join(" ");

  return (
    <svg
      role="img"
      aria-label="Buy and sell volume per bucket with cumulative delta line"
      viewBox={`0 0 ${bars.length} 100`}
      preserveAspectRatio="none"
      className="min-h-0 w-full flex-1"
    >
      {bars.map((b, i) => (
        <g key={b.start}>
          <rect x={i + 0.1} width={0.8} y={100 - height(b.buy)} height={height(b.buy)} className="fill-pos/60" />
          <rect x={i + 0.1} width={0.8} y={100 - height(b.buy + b.sell)} height={height(b.sell)} className="fill-neg/60" />
        </g>
      ))}
      <polyline points={deltaLine} fill="none" strokeWidth={1.5} vectorEffect="non-scaling-stroke" className="stroke-foreground" />
    </svg>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  return (
    <div className="flex items-center justify-between text-[12px]">
      <span className="text-muted-foreground">Bar size</span>
      <ToggleGroup
        type="single"
        size="sm"
        variant="outline"
        value={String(config.bucketMs)}
        onValueChange={(v) => v && onChange({ ...config, bucketMs: Number(v) as BucketMs })}
      >
        {BUCKETS.map((b) => (
          <ToggleGroupItem key={b.ms} value={String(b.ms)}>
            {b.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </div>
  );
}

const aggr: WidgetModule<Config> = {
  type: "aggr",
  title: "Aggr",
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" }, bucketMs: 5000 },
  defaultSize: { w: 4, h: 8 },
  minSize: { w: 3, h: 5 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" ? true : "Not supported for this venue"),
};

export default aggr;
