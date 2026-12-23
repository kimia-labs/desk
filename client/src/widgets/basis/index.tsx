import { WidgetEmpty, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { source } from "@/data/source";
import { formatNumber, formatPct } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { ExchangeLogo } from "@/components/market";
import { VENUE_LABEL, type MarketRef, type Venue } from "@/model";
import { useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import type { WidgetModule } from "@/widgets/types";
import { OWN_VENUES, baseOf, basisRows } from "./basis";

const DERIV_MS = 60_000;
const SPOT_MS = 30_000;
const num = "px-2 text-right tabular-nums";

const fmtBps = (v?: number) => (v === undefined ? "–" : `${v < 0 ? "−" : "+"}${formatNumber(Math.abs(v), 1)}`);

function View({ market }: { market: MarketRef }) {
  const all = useMarket((s) => s.markets);
  const tickers = useSampledTickers();
  const own = all.filter((m) => m.kind === "perp" && m.symbol === market.symbol && OWN_VENUES.includes(m.venue));
  useSubs(own.map(tickerSub));

  const deriv = usePoll(() => source.derivatives(), DERIV_MS, []);
  const cg = deriv.data?.filter((t) => baseOf(t.symbol) === market.symbol) ?? [];
  const coinId = cg.find((t) => t.coinId)?.coinId;
  const spot = usePoll(
    async () => {
      const mint = coinId && (await source.coin(coinId)).solanaMint;
      return mint ? (await source.tokenOverview(mint)).priceUsd : null;
    },
    SPOT_MS,
    [coinId],
  );

  if (deriv.loading) return <WidgetLoading />;
  if (!deriv.data) return <WidgetEmpty message={cgErrorCopy(deriv.error!)} />;
  const rows = basisRows(
    cg,
    own.map((m) => ({ venue: m.venue, symbol: m.name, ticker: tickers[m.id] })),
    spot.data ?? undefined,
  );
  if (rows.length === 0) return <WidgetEmpty message={`No perp quotes for ${market.symbol}.`} />;

  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <p className="flex shrink-0 justify-between px-3 py-1.5 text-muted-foreground">
        <span>Solana spot</span>
        <span className="tabular-nums text-foreground">{spot.data ? `$${spot.data.toPrecision(6)}` : "no Solana spot"}</span>
      </p>
      <table className="w-full">
        <thead className="sticky top-0 border-y border-line bg-panel text-muted-foreground">
          <tr>
            <th className="px-2 py-1.5 text-left font-normal">Venue</th>
            <th className={`${num} font-normal`}>Perp</th>
            <th className={`${num} font-normal`}>vs index bps</th>
            <th className={`${num} font-normal`}>vs spot bps</th>
            <th className={`${num} font-normal`}>Funding APR</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={`${r.exchange}:${r.symbol}`} className="border-b border-line/50">
              <td className="truncate px-2 py-1">
                <ExchangeLogo exchange={r.exchange} className="mr-1.5 inline-flex align-[-2px]" />
                {VENUE_LABEL[r.exchange as Venue] ?? r.exchange} · {r.symbol}
              </td>
              <td className={num}>{r.perpPx.toPrecision(6)}</td>
              <td className={num}>{fmtBps(r.basisBps)}</td>
              <td className={num}>{fmtBps(r.onchainBps)}</td>
              <td className={num}>{r.fundingApr === undefined ? "–" : formatPct(r.fundingApr)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const basis: WidgetModule<Record<string, never>> = {
  type: "basis",
  title: "Basis monitor",
  group: "Market data",
  usesMarket: true,
  marketKind: "perp",
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 6, h: 10 },
  minSize: { w: 4, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Pick the perp from the header.</p>,
  View,
};

export default basis;
