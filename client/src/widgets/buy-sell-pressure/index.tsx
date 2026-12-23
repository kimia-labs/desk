import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { useSubs } from "@/data/connect";
import type { MarketRef, PoolStats } from "@/model";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { FlowChart } from "./FlowChart";
import { pressure } from "./pressure";

type Config = { market?: MarketRef };

const pct = (share: number) => `${Math.round(share * 100)}%`;

function View({ market: ref }: { config: Config; market: MarketRef }) {
  const pool = findMarket(ref)?.pool;
  if (!pool) return <WidgetEmpty message="Pick a spot token." />;
  return <Live pool={pool} />;
}

function Live({ pool }: { pool: string }) {
  useSubs([{ type: "pool_stats", pool }]);
  const stats = useMarket((s) => s.poolStats[pool]);
  if (!stats) return <WidgetLoading />;
  if (!stats.windows.length) return <WidgetEmpty message="No trades in this pool yet." />;
  return <PressureTable stats={stats} />;
}

export function PressureTable({ stats }: { stats: PoolStats }) {
  return (
    <div className="flex h-full flex-col gap-2 overflow-auto p-3 text-[12px]">
      <FlowChart windows={stats.windows} />
      {stats.windows.map(pressure).map((p) => (
        <div key={p.window} className="flex flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <span className="w-8 tabular-nums uppercase text-muted-foreground">{p.window}</span>
            <Bar share={p.usd} label="Buy USD" />
          </div>
          <div className="flex items-center gap-2 pl-10 text-[11px] text-muted-foreground">
            <Bar share={p.buyers} label="Buyers" thin />
          </div>
        </div>
      ))}
    </div>
  );
}

function Bar({ share, label, thin }: { share?: number; label: string; thin?: boolean }) {
  return (
    <>
      <div className={`flex flex-1 overflow-hidden rounded-sm bg-panel-2 ${thin ? "h-1" : "h-2"}`} role="img" aria-label={`${label} ${share === undefined ? "none" : pct(share)}`}>
        {share !== undefined && (
          <>
            <div className="bg-pos" style={{ width: `${share * 100}%` }} />
            <div className="flex-1 bg-neg" />
          </>
        )}
      </div>
      <span className="w-24 text-right tabular-nums">
        {label} {share === undefined ? "–" : pct(share)}
      </span>
    </>
  );
}

const buySellPressure: WidgetModule<Config> = {
  type: "buy-sell-pressure",
  title: "Buy/sell pressure",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Buy share of USD volume and of unique traders, per window.</p>,
  View,
  group: "Market data",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default buySellPressure;
