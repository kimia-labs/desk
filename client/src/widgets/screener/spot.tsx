import { TokenIcon } from "@/components/TokenIcon";
import { useReducer } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { ChangeText } from "@/components/market";
import { source } from "@/data/source";
import { formatCompactUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";

const POLL_MS = 120_000;
const num = "w-[12ch] px-2 text-right tabular-nums";
const usd = (v?: number) => (v === undefined ? "—" : formatCompactUsd(v));

/** Top Solana pools by 24h volume (CoinGecko megafilter), filtered by symbol. */
export function SpotTable({ query }: { query: string }) {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.poolFilter({ sort: "h24_volume_usd_desc" }), POLL_MS, [attempt]);
  if (!data) return error ? <WidgetError message={cgErrorCopy(error)} onRetry={retry} /> : <WidgetLoading />;
  const q = query.trim().toUpperCase();
  const rows = data.filter((p) => !q || p.baseSymbol.toUpperCase().includes(q));
  if (rows.length === 0) return <WidgetEmpty message="No pools match." />;

  return (
    <div className="h-full overflow-auto">
      <table className="w-full text-[12px]">
        <thead className="sticky top-0 border-b border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Token</th>
            <th className={`${num} font-normal`}>Price</th>
            <th className={`${num} font-normal`}>24h</th>
            <th className={`${num} font-normal`}>Volume</th>
            <th className={`${num} font-normal`}>Liquidity</th>
            <th className={`${num} font-normal`}>FDV</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((p) => (
            <tr key={p.address} className="h-[var(--row-h)] hover:bg-panel-2">
              <td className="truncate px-2 font-medium" title={`${p.name} · ${p.dex}`}>
                <TokenIcon mint={p.baseMint} symbol={p.baseSymbol} />
                {p.baseSymbol}
              </td>
              <td className={num}>${p.priceUsd.toPrecision(4)}</td>
              <td className={num}>{p.change24h === undefined ? "—" : <ChangeText value={p.change24h} />}</td>
              <td className={num}>{usd(p.volume24hUsd)}</td>
              <td className={num}>{usd(p.reserveUsd)}</td>
              <td className={num}>{usd(p.fdvUsd)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
