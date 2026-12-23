import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Market, MarketRef, Trade } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useSubs } from "@/data/connect";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { DEFAULT_MIN_USD, tradeUsd, whaleThreshold } from "@/widgets/whale-alerts/whales";

type Config = { market?: MarketRef };

const time = (ms: number) => new Date(ms).toLocaleTimeString("en-GB", { hour12: false });
const th = "px-3 py-1.5 font-normal text-muted-foreground";
const num = "px-3 py-0.5 text-right font-mono tabular-nums";

/** Shared by trades + liquidations: subscribes the market's prints, renders `pick(store)`. */
export function Tape({ market: ref, pick, empty }: { market: MarketRef; pick: "trades" | "liquidations"; empty: string }) {
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  return (
    <FeedGate venues={[market.venue]}>
      <Rows market={market} pick={pick} empty={empty} />
    </FeedGate>
  );
}

function Rows({ market, pick, empty }: { market: Market; pick: "trades" | "liquidations"; empty: string }) {
  useSubs([{ type: "trades", venue: market.venue, symbol: market.symbol }]);
  const rows = useMarket((s) => s[pick][market.id]) ?? [];
  const whale = whaleThreshold(DEFAULT_MIN_USD, useMarket((s) => s.tickers[market.id]?.liquidityUsd));
  if (!rows.length) return <WidgetEmpty message={empty} />;
  return (
    <div className="h-full overflow-auto">
      <table className="w-full table-fixed text-[12px]">
        <thead className="sticky top-0 border-b border-line bg-panel">
          <tr>
            <th className={cn(th, "text-left")}>Price</th>
            <th className={cn(th, "text-right")}>Size</th>
            <th className={cn(th, "text-right")}>Time</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((t: Trade, i) => (
            <tr key={`${t.time}:${i}`} className={cn(tradeUsd(t) >= whale && "bg-warn/15")}>
              <td className={cn(num, "text-left", t.side === "buy" ? "text-pos" : "text-neg")}>
                <span className="sr-only">
                  {t.side === "buy" ? "Buy" : "Sell"} {tradeUsd(t) >= whale && "whale "}
                </span>
                {formatNumber(t.price, market.decimals)}
              </td>
              <td className={num}>{formatNumber(t.size, t.size < 1 ? 4 : 2)}</td>
              <td className={cn(num, "text-muted-foreground")}>{time(t.time)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function View({ market }: { config: Config; market: MarketRef }) {
  return <Tape market={market} pick="trades" empty="Waiting for trades." />;
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Live prints for the linked market. Green = taker buy. Highlighted = whale trade.</p>;
}

const trades: WidgetModule<Config> = {
  type: "trades",
  title: "Trades tape",
  defaultConfig: {},
  defaultSize: { w: 3, h: 10 },
  minSize: { w: 2, h: 5 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" || m.kind === "spot" ? true : "Not supported for this venue"),
};

export default trades;
