import { QuickBuyButton } from "@/components/QuickBuyButton";
import { QuickBuyRow } from "@/overlays/settings/sections/QuickBuyRow";
import { TokenIcon } from "@/components/TokenIcon";
import { useReducer } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { ChangeText } from "@/components/market";
import { source } from "@/data/source";
import { formatCompactUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { useSettings } from "@/store/settings";
import type { WidgetModule } from "@/widgets/types";

// 1 credit per poll: the Trending budget line.
const POLL_MS = 60_000;
const num = "px-2 text-right tabular-nums";

function View() {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const hasQuickBuy = useSettings((s) => s.quickBuyUsd !== null);
  const { data, error } = usePoll(() => source.trendingPools(), POLL_MS, [attempt]);
  if (!data) return error ? <WidgetError message={cgErrorCopy(error)} onRetry={retry} /> : <WidgetLoading />;
  if (data.length === 0) return <WidgetEmpty message="No trending pools right now." />;

  return (
    <div className="h-full overflow-auto text-[12px]">
      <table className="w-full">
        <thead className="sticky top-0 border-b border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Token</th>
            <th className="px-2 py-1.5 text-left font-normal">DEX</th>
            <th className={`${num} font-normal`}>Price</th>
            <th className={`${num} font-normal`}>24h</th>
            <th className={`${num} font-normal`}>Volume</th>
            <th className={`${num} font-normal`}>Liquidity</th>
            {hasQuickBuy && <th className={`${num} font-normal`}>Buy</th>}
          </tr>
        </thead>
        <tbody>
          {data.map((p) => (
            <tr key={p.address} className="border-b border-line/50">
              <td className="truncate px-2 py-1" title={p.baseMint}>
                <TokenIcon mint={p.baseMint} symbol={p.baseSymbol} />
                {p.baseSymbol}
              </td>
              <td className="truncate px-2 text-muted-foreground">{p.dex}</td>
              <td className={num}>${p.priceUsd.toPrecision(4)}</td>
              <td className={num}>{p.change24h === undefined ? "–" : <ChangeText value={p.change24h} />}</td>
              <td className={num}>{p.volume24hUsd === undefined ? "–" : formatCompactUsd(p.volume24hUsd)}</td>
              <td className={num}>{p.reserveUsd === undefined ? "–" : formatCompactUsd(p.reserveUsd)}</td>
              {hasQuickBuy && (
                <td className={num}>
                  <QuickBuyButton mint={p.baseMint} ticker={p.baseSymbol} />
                </td>
              )}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const trending: WidgetModule<Record<string, never>> = {
  type: "trending",
  title: "Trending",
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 6, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => (
    <>
      <p className="text-[12px] text-muted-foreground">Trending Solana pools on CoinGecko.</p>
      <QuickBuyRow isStacked />
    </>
  ),
  View,
};

export default trending;
