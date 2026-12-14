import { WidgetEmpty, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatCompactUsd, formatNumber, formatPct } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import type { MarketRef } from "@/model";
import { findMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { rankPools, routedPx } from "./rank";

const POOLS_MS = 30_000;
const ROUTE_MS = 15_000;
/** Routed reference buy, USD. */
const ROUTE_USD = "100";
const num = "px-2 text-right font-mono tabular-nums";

const usd = (px: number) => `$${px.toPrecision(6)}`;

function View({ market }: { market: MarketRef }) {
  const mint = findMarket(market)?.address;
  return mint ? <Pools mint={mint} /> : <WidgetEmpty message="Pick a spot token." />;
}

function Pools({ mint }: { mint: string }) {
  const pools = usePoll(() => source.tokenPools(mint), POOLS_MS, [mint]);
  const routed = usePoll(
    () => source.spotQuote({ mint, side: "buy", size: { unit: "usd", value: ROUTE_USD }, slippageBps: 50 }),
    ROUTE_MS,
    [mint],
  );
  if (pools.loading) return <WidgetLoading />;
  if (!pools.data) return <WidgetEmpty message={cgErrorCopy(pools.error!)} />;
  const rows = rankPools(pools.data);
  if (rows.length === 0) return <WidgetEmpty message="No priced pools for this token." />;

  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <p className="flex shrink-0 justify-between px-3 py-1.5 text-muted-foreground">
        <span>Jupiter route (${ROUTE_USD} buy)</span>
        <span className="font-mono text-foreground tabular-nums">{routed.data ? `${usd(routedPx(routed.data))} · ${routed.data.routeLabel}` : "n/a"}</span>
      </p>
      <table className="w-full">
        <thead className="sticky top-0 border-y border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Pool</th>
            <th className={`${num} font-normal`}>Price</th>
            <th className={`${num} font-normal`}>vs best</th>
            <th className={`${num} font-normal`}>Fee</th>
            <th className={`${num} font-normal`}>Liquidity</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((p) => (
            <tr key={p.address} className="border-b border-line/50">
              <td className="truncate px-2 py-1" title={p.address}>
                {p.dex} · {p.name}
              </td>
              <td className={num}>{usd(p.priceUsd)}</td>
              <td className={num}>{p.deviation === 0 ? "best" : formatPct(p.deviation)}</td>
              <td className={num}>{p.feeFrac === undefined ? "–" : `${formatNumber(p.feeFrac * 100)}%`}</td>
              <td className={num}>{p.reserveUsd === undefined ? "–" : formatCompactUsd(p.reserveUsd)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const bestPrice: WidgetModule<Record<string, never>> = {
  type: "best-price",
  title: "Best price",
  group: "Place trades",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Pick the token from the header.</p>,
  View,
};

export default bestPrice;
