import { useSampledTickers } from "@/store/useSampledTickers";
import { VenueLogo } from "@/components/market";
import { formatCompactUsd, formatNumber } from "@/lib/format";
import { VENUE_LABEL, type MarketRef } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { resolveMarkets } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };

function View({ market }: { config: Config; market: MarketRef }) {
  const markets = resolveMarkets({ symbol: market.symbol, venue: "merged" });
  useSubs(markets.map(tickerSub));
  const tickers = useSampledTickers();
  if (!markets.length) return <WidgetEmpty message="No perp markets for this coin." />;

  const rows = markets.map((m) => ({ m, oi: tickers[m.id]?.openInterestUsd }));
  const total = rows.reduce((s, r) => s + (r.oi ?? 0), 0);

  return (
    <FeedGate venues={markets.map((m) => m.venue)} partial>
      <div className="flex flex-col gap-3 p-3 text-[12px]">
        <div className="flex items-baseline justify-between">
          <span className="text-muted-foreground">Open interest</span>
          <span className="font-mono text-[15px] font-medium">{formatCompactUsd(total)}</span>
        </div>
        {rows.map(({ m, oi }) => {
          const share = oi !== undefined && total > 0 ? oi / total : 0;
          return (
            <div key={m.id} className="flex flex-col gap-1">
              <div className="flex items-center gap-1.5">
                <VenueLogo venue={m.venue} /> {VENUE_LABEL[m.venue]}
                <span className="ml-auto font-mono tabular-nums">
                  {oi === undefined ? "—" : `${formatCompactUsd(oi)} · ${formatNumber(share * 100, 0)}%`}
                </span>
              </div>
              <div className="h-1.5 rounded-full bg-panel-2" aria-hidden>
                <div className="h-full rounded-full bg-foreground/40" style={{ width: `${share * 100}%` }} />
              </div>
            </div>
          );
        })}
        {/* no venue exposes long/short account ratio yet */}
        <p className="text-[11px] text-muted-foreground">Long/short ratio not supported for these venues.</p>
      </div>
    </FeedGate>
  );
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Follows the linked coin across every perp venue.</p>;
}

const oi: WidgetModule<Config> = {
  type: "oi",
  title: "OI / Long-short",
  defaultConfig: {},
  defaultSize: { w: 4, h: 6 },
  minSize: { w: 3, h: 4 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  allowsMerged: true,
  supports: (m) => (m.kind === "perp" ? true : "Perps only"),
};

export default oi;
