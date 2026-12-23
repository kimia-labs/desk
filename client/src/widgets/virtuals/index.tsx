import { TokenIcon } from "@/components/TokenIcon";
import { useReducer } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { ChangeText } from "@/components/market";
import { source } from "@/data/source";
import { formatCompactUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { SafetyBadge } from "@/widgets/token-safety/SafetyBadge";
import type { WidgetModule } from "@/widgets/types";

const POLL_MS = 60_000;
// Each row's badge polls safety (4 credits / 5 min), so keep the list short.
const ROWS = 10;
const num = "px-2 text-right tabular-nums";

function View() {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(
    () => source.poolFilter({ dexes: ["virtuals-solana"], sort: "h24_volume_usd_desc" }),
    POLL_MS,
    [attempt],
  );
  if (!data) return error ? <WidgetError message={cgErrorCopy(error)} onRetry={retry} /> : <WidgetLoading />;
  if (data.length === 0) return <WidgetEmpty message="No Virtuals pools right now." />;

  return (
    <div className="h-full overflow-auto text-[12px]">
      <table className="w-full">
        <thead className="sticky top-0 border-b border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Token</th>
            <th className={`${num} font-normal`}>Price</th>
            <th className={`${num} font-normal`}>24h</th>
            <th className={`${num} font-normal`}>Volume</th>
            <th className={`${num} font-normal`}>Liquidity</th>
            <th className={`${num} font-normal`}>Safety</th>
          </tr>
        </thead>
        <tbody>
          {data.slice(0, ROWS).map((p) => (
            <tr key={p.address} className="border-b border-line/50">
              <td className="truncate px-2 py-1" title={p.baseMint}>
                <TokenIcon mint={p.baseMint} symbol={p.baseSymbol} />
                {p.baseSymbol}
              </td>
              <td className={num}>${p.priceUsd.toPrecision(4)}</td>
              <td className={num}>{p.change24h === undefined ? "–" : <ChangeText value={p.change24h} />}</td>
              <td className={num}>{p.volume24hUsd === undefined ? "–" : formatCompactUsd(p.volume24hUsd)}</td>
              <td className={num}>{p.reserveUsd === undefined ? "–" : formatCompactUsd(p.reserveUsd)}</td>
              <td className={num}>
                <SafetyBadge mint={p.baseMint} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const virtuals: WidgetModule<Record<string, never>> = {
  type: "virtuals",
  title: "Virtuals",
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 5, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Top Virtuals pools on Solana by 24h volume.</p>,
  View,
};

export default virtuals;
