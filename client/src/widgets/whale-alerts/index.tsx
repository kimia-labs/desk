import { useMemo, useReducer, useState } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { tickerSub, useSubs } from "@/data/connect";
import { source } from "@/data/source";
import { formatCompactUsd, shortKey } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import type { Market, MarketRef, Trade } from "@/model";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { DEFAULT_MIN_USD, mergeWhales, whaleThreshold } from "./whales";

type Config = { market?: MarketRef; minUsd?: number };

// REST backfills what the G2 tape missed; the tape carries the live prints.
const REST_POLL_MS = 120_000;
const NO_TRADES: Trade[] = [];
const time = (ms: number) => new Date(ms).toLocaleTimeString("en-GB", { hour12: false });
const th = "px-2 py-1.5 font-normal text-muted-foreground";
const num = "px-2 py-0.5 text-right font-mono tabular-nums";

function View({ config, market: ref }: { config: Config; market: MarketRef }) {
  const market = findMarket(ref);
  if (!market?.pool) return <WidgetEmpty message="Pick a spot token." />;
  return <Alerts market={market} pool={market.pool} minUsd={config.minUsd ?? DEFAULT_MIN_USD} />;
}

function Alerts({ market, pool, minUsd }: { market: Market; pool: string; minUsd: number }) {
  useSubs([tickerSub(market), { type: "trades", venue: market.venue, symbol: market.symbol }]);
  const reserve = useMarket((s) => s.tickers[market.id]?.liquidityUsd);
  const stream = useMarket((s) => s.trades[market.id]) ?? NO_TRADES;
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.poolTrades(pool, minUsd), REST_POLL_MS, [pool, minUsd, attempt]);
  const threshold = whaleThreshold(minUsd, reserve);
  const rows = useMemo(() => mergeWhales(stream, data ?? [], pool, threshold), [stream, data, pool, threshold]);

  if (!rows.length) {
    if (error) return <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
    if (!data) return <WidgetLoading />;
    return <WidgetEmpty message={`No trades ≥ ${formatCompactUsd(threshold)} yet.`} />;
  }
  return (
    <div className="h-full overflow-auto text-[12px]">
      <table className="w-full table-fixed">
        <thead className="sticky top-0 border-b border-line bg-panel">
          <tr>
            <th className={cn(th, "text-left")}>Side</th>
            <th className={cn(th, "text-right")}>USD</th>
            <th className={cn(th, "text-right")}>Trader</th>
            <th className={cn(th, "text-right")}>Time</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((t) => (
            <tr key={t.tx} className="border-b border-line/50">
              <td className={cn("px-2 py-0.5", t.side === "buy" ? "text-pos" : "text-neg")}>{t.side === "buy" ? "Buy" : "Sell"}</td>
              <td className={num}>{formatCompactUsd(t.usd)}</td>
              <td className={cn(num, "text-muted-foreground")} title={t.trader}>
                {t.trader && shortKey(t.trader)}
              </td>
              <td className={cn(num, "text-muted-foreground")}>{time(t.at)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const [usd, setUsd] = useState(String(config.minUsd ?? DEFAULT_MIN_USD));
  return (
    <div className="flex flex-col gap-1.5 text-[12px]">
      <Label htmlFor="whale-min-usd">Minimum trade (USD)</Label>
      <NumericInput
        id="whale-min-usd"
        decimals={0}
        min={0}
        value={usd}
        onChange={(v) => {
          setUsd(v);
          if (v !== "" && Number(v) >= 0) onChange({ ...config, minUsd: Number(v) });
        }}
      />
      <p className="text-muted-foreground">A whale trade is at least this, or 1% of the pool's liquidity if higher.</p>
    </div>
  );
}

const whaleAlerts: WidgetModule<Config> = {
  type: "whale-alerts",
  title: "Whale alerts",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default whaleAlerts;
