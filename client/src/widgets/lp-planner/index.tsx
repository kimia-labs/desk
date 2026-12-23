import { useMemo, useReducer, useState } from "react";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatCompactUsd, formatNumber, formatPct } from "@/lib/format";
import { avgDailyVolume, feeFrac, planPool, rank, shortHistory } from "@/lib/lp";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import type { Candle, MarketRef, PoolInfo } from "@/model";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef; horizonDays: number; rangePct: number };

const POLL_MS = 15 * 60_000;
const MAX_POOLS = 5;
const LOOKBACK_S = 90 * 86_400;
const th = "sticky top-0 bg-panel px-2 py-1.5 font-normal text-muted-foreground";
const td = "px-2 py-1 text-right font-mono tabular-nums";

/** Deepest pools of the token, fee-enriched from `/pools/multi`, with 90 d of 1h candles each. */
async function load(mint: string): Promise<{ pool: PoolInfo; candles: Candle[] }[]> {
  const deepest = (await source.tokenPools(mint))
    .filter((p) => p.poolType !== "curve" && (p.reserveUsd ?? 0) > 0)
    .sort((a, b) => (b.reserveUsd ?? 0) - (a.reserveUsd ?? 0))
    .slice(0, MAX_POOLS);
  const missing = deepest.filter((p) => p.feeFrac === undefined).map((p) => p.address);
  const fees = new Map((missing.length ? await source.pools(missing) : []).map((p) => [p.address, p.feeFrac]));
  const to = Math.floor(Date.now() / 1000);
  return Promise.all(
    deepest.map(async (p) => ({
      pool: { ...p, feeFrac: p.feeFrac ?? fees.get(p.address) },
      candles: await source.poolCandles(p.address, "1h", to - LOOKBACK_S, to),
    })),
  );
}

const isConcentrated = (p: PoolInfo) => p.poolType === "clmm" || p.poolType === "dlmm";

function View({ config, market }: { config: Config; market: MarketRef }) {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => load(market.symbol), POLL_MS, [market.symbol, attempt]);
  const { horizonDays: h, rangePct } = config;
  const { rows, skipped } = useMemo(() => {
    const skipped: string[] = [];
    const planned = (data ?? []).flatMap(({ pool, candles }) => {
      const fee = feeFrac(pool);
      // shortcut: USD closes, exact only for stable-quoted pairs; use quote-denominated candles once the route serves them
      const poolFees = pool.reserveUsd ? (fee.frac * avgDailyVolume(candles) * h) / pool.reserveUsd : 0;
      const width = isConcentrated(pool) ? 1 + rangePct / 100 : undefined;
      const plan = planPool(candles.map((c) => c.close), h, poolFees, width);
      if (!plan) skipped.push(pool.name);
      return plan ? [{ pool, fee, plan, short: shortHistory(candles) }] : [];
    });
    return { rows: rank(planned), skipped };
  }, [data, h, rangePct]);

  if (!data) {
    if (!error) return <WidgetLoading />;
    if (error.code === "not_found") return <WidgetEmpty message={cgErrorCopy(error)} />;
    return <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
  }
  if (!rows.length) return <WidgetEmpty message={`No pool has more than ${h} d of history.`} />;
  const now = Date.now() / 1000;
  return (
    <div className="h-full overflow-auto">
      <table className="w-full text-[12px]">
        <thead>
          <tr>
            <th className={cn(th, "text-left")}>Pool</th>
            <th className={cn(th, "text-right")}>Fee</th>
            <th className={cn(th, "text-right")}>Vol 24h</th>
            <th className={cn(th, "text-right")}>Reserve</th>
            <th className={cn(th, "text-right")}>Age</th>
            <th className={cn(th, "text-right")}>IL p50</th>
            <th className={cn(th, "text-right")} title="5th percentile of signed IL">
              IL tail
            </th>
            <th
              className={cn(th, "text-right")}
              title={`Pool-average fee APR over ${h} d. Concentrated pools: range ±${rangePct}% centred on the opening price in log terms, fees only while in range.`}
            >
              Fees {h}d
            </th>
            <th className={cn(th, "text-right")}>Net p50</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ pool, fee, plan, short }) => (
            <tr key={pool.address} className="border-b border-line/50">
              <td className="px-2 py-1">
                <div>{pool.name}</div>
                <div className="text-[10px] text-muted-foreground">
                  {pool.dex}
                  {isConcentrated(pool) && ` · ${pool.poolType} · in range ${formatNumber(plan.inRange * 100, 0)}%`}
                  {short && <span className="text-warn"> · under 7 d history</span>}
                </div>
              </td>
              <td className={td}>
                {formatNumber(fee.frac * 100, 2)}%{fee.assumed && <span className="block text-[10px] text-warn">assumed fee</span>}
              </td>
              <td className={td}>{pool.volume24hUsd === undefined ? "–" : formatCompactUsd(pool.volume24hUsd)}</td>
              <td className={td}>{pool.reserveUsd === undefined ? "–" : formatCompactUsd(pool.reserveUsd)}</td>
              <td className={td}>{pool.createdAt === undefined ? "–" : `${Math.floor((now - pool.createdAt) / 86_400)}d`}</td>
              <td className={cn(td, "text-neg")}>{formatPct(plan.ilP50)}</td>
              <td className={cn(td, "text-neg")}>{formatPct(plan.ilP5)}</td>
              <td className={td}>{formatPct(plan.fees)}</td>
              <td className={cn(td, plan.net < 0 ? "text-neg" : "text-pos")}>{formatPct(plan.net)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {skipped.length > 0 && <p className="px-2 py-1 text-[10px] text-warn">Under {h} d history, not planned: {skipped.join(", ")}</p>}
    </div>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const [days, setDays] = useState(String(config.horizonDays));
  const [range, setRange] = useState(String(config.rangePct));
  return (
    <div className="flex flex-col gap-1.5 text-[12px]">
      <Label htmlFor="lp-planner-horizon">Holding period (days)</Label>
      <NumericInput
        id="lp-planner-horizon"
        decimals={0}
        min={1}
        value={days}
        onChange={(v) => {
          setDays(v);
          if (Number(v) >= 1 && Number(v) <= 60) onChange({ ...config, horizonDays: Number(v) });
        }}
      />
      <Label htmlFor="lp-planner-range">Concentrated range (± %)</Label>
      <NumericInput
        id="lp-planner-range"
        decimals={0}
        min={1}
        value={range}
        onChange={(v) => {
          setRange(v);
          if (Number(v) >= 1) onChange({ ...config, rangePct: Number(v) });
        }}
      />
      <p className="text-muted-foreground">Rolling windows over 90 d of 1h closes. Range is [P₀/(1+r), P₀·(1+r)].</p>
    </div>
  );
}

const lpPlanner: WidgetModule<Config> = {
  type: "lp-planner",
  title: "LP planner",
  defaultConfig: { horizonDays: 7, rangePct: 20 },
  defaultSize: { w: 7, h: 16 },
  minSize: { w: 4, h: 8 },
  Settings,
  View,
  group: "Tools",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default lpPlanner;
