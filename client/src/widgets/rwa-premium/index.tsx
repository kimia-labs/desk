import { CoinIcon } from "@/components/market";
import { useRef } from "react";
import { WidgetEmpty, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { source } from "@/data/source";
import { formatPct, formatUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import type { WidgetModule } from "@/widgets/types";
import { PHOENIX, status, withPhoenix } from "./rwa";

const POLL_MS = 120_000;
const num = "px-2 text-right tabular-nums";
const SOURCE = { phoenix: "Phoenix", pacifica: "Pacifica", cg_index: "CG index" } as const;

function View() {
  const markets = useMarket((s) => s.markets);
  const tickers = useSampledTickers();
  const phoenix = markets.filter((m) => m.venue === "phoenix" && m.kind === "perp" && Object.values(PHOENIX).includes(m.symbol));
  useSubs(phoenix.map(tickerSub));

  // last 3 index reads per mint (rwaId repeats across issuers), for commodity staleness
  const seen = useRef(new Map<string, number[]>());
  const poll = usePoll(
    async () => {
      const rows = await source.rwa();
      for (const q of rows) if (q.refPriceUsd !== undefined) seen.current.set(q.mint, [...(seen.current.get(q.mint) ?? []), q.refPriceUsd].slice(-3));
      return rows;
    },
    POLL_MS,
    [],
  );

  if (poll.loading) return <WidgetLoading />;
  if (!poll.data) return <WidgetEmpty message={cgErrorCopy(poll.error!)} />;
  if (poll.data.length === 0) return <WidgetEmpty message="No tokenized assets." />;
  const now = new Date();
  const rows = poll.data.map((q) => {
    const market = phoenix.find((m) => m.symbol === PHOENIX[q.rwaId]);
    return withPhoenix(q, market && tickers[market.id]?.indexPrice);
  });

  return (
    <div className="h-full overflow-auto text-[12px]">
      <table className="w-full">
        <thead className="sticky top-0 border-b border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Asset</th>
            <th className="px-2 py-1.5 text-left font-normal">Issuer</th>
            <th className={`${num} font-normal`}>Token</th>
            <th className={`${num} font-normal`}>Reference</th>
            <th className={`${num} font-normal`}>Premium</th>
            <th className="px-2 py-1.5 text-left font-normal">Market</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((q) => {
            const s = status(q.assetType, now, seen.current.get(q.mint) ?? []);
            return (
              <tr key={q.mint} className="border-b border-line/50">
                <td className="truncate px-2 py-1">
                  <CoinIcon symbol={PHOENIX[q.rwaId] ?? q.name} src={PHOENIX[q.rwaId] ? undefined : ""} size={16} className="mr-1.5 inline-flex align-middle" />
                  {q.name} · {q.tokenSymbol}
                </td>
                <td className="truncate px-2 py-1 text-muted-foreground">{q.issuer ?? "–"}</td>
                <td className={num}>{q.tokenPriceUsd === undefined ? "–" : formatUsd(q.tokenPriceUsd)}</td>
                <td className={num} title={q.refSource && SOURCE[q.refSource]}>
                  {q.refPriceUsd === undefined ? "n/a" : formatUsd(q.refPriceUsd)}
                </td>
                <td className={`${num} ${s === "open" ? "" : "text-muted-foreground"}`}>{q.premium === undefined ? "n/a" : formatPct(q.premium)}</td>
                <td className={`px-2 py-1 ${s === "open" ? "" : "text-muted-foreground"}`}>{s}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

const rwaPremium: WidgetModule<Record<string, never>> = {
  type: "rwa-premium",
  title: "RWA premium",
  group: "Market data",
  usesMarket: false,
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 7, h: 10 },
  minSize: { w: 4, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Nothing to set.</p>,
  View,
};

export default rwaPremium;
