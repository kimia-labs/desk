import { useSampledTickers } from "@/store/useSampledTickers";
import { VenueLogo } from "@/components/market";
import { formatPct } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type MarketRef } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { resolveMarkets } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };

const HOURS_PER_YEAR = 24 * 365;
const th = "px-3 py-1.5 font-normal text-muted-foreground";
const num = "w-[12ch] px-3 text-right font-mono tabular-nums";

function View({ market }: { config: Config; market: MarketRef }) {
  // any venue picked → compare coin across every perp venue
  const markets = resolveMarkets({ symbol: market.symbol, venue: "merged" });
  useSubs(markets.map(tickerSub));
  const tickers = useSampledTickers();
  if (!markets.length) return <WidgetEmpty message="No perp markets for this coin." />;

  const rows = markets.map((m) => ({ m, rate: tickers[m.id]?.fundingLong }));
  const rates = rows.flatMap((r) => (r.rate === undefined ? [] : [r.rate]));
  const spread = rates.length > 1 ? (Math.max(...rates) - Math.min(...rates)) * HOURS_PER_YEAR : undefined;

  return (
    <FeedGate venues={markets.map((m) => m.venue)} partial>
      <table className="w-full text-[12px]">
        <thead className="border-b border-line">
          <tr>
            <th className={cn(th, "text-left")}>Venue</th>
            <th className={cn(th, "text-right")}>1h</th>
            <th className={cn(th, "text-right")}>APR</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ m, rate }) => (
            <tr key={m.id} className="h-[var(--row-h)]">
              <td className="px-3">
                <span className="inline-flex items-center gap-1.5">
                  <VenueLogo venue={m.venue} /> {VENUE_LABEL[m.venue]}
                </span>
              </td>
              <td className={num}>{rate === undefined ? "—" : formatPct(rate, 4)}</td>
              <td className={cn(num, rate !== undefined && (rate >= 0 ? "text-pos" : "text-neg"))}>
                {rate === undefined ? "—" : formatPct(rate * HOURS_PER_YEAR)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {spread !== undefined && (
        <p className="px-3 py-2 text-[11px] text-muted-foreground">
          APR spread <span className="font-mono text-foreground">{formatPct(spread)}</span> · positive = longs pay
        </p>
      )}
    </FeedGate>
  );
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Follows the linked coin across every perp venue.</p>;
}

const funding: WidgetModule<Config> = {
  type: "funding",
  title: "Funding compare",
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

export default funding;
