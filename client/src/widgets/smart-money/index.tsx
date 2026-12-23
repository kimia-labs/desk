import { useEffect, useReducer, useRef } from "react";
import { toast } from "sonner";
import { source } from "@/data/source";
import { formatCompactUsd, formatTimeAgo, shortKey } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import type { MarketRef } from "@/model";
import { WidgetEmpty, WidgetError, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { SAFETY_POLL_MS } from "@/widgets/token-safety/SafetyBadge";
import type { WidgetModule } from "@/widgets/types";
import { devSells, tradesOf } from "./trades";

type Config = { market?: MarketRef };

const POLL_MS = 300_000;
/** Wallet set size: one credit each per poll. */
const WATCHED = 5;
/** Older dev sells already show as "Dev sold" in token safety. */
const DEV_SELL_WINDOW_SECS = 86_400;

function useDevWatch(mint: string) {
  const dev = usePoll(() => source.tokenSafety(mint), SAFETY_POLL_MS, [mint]).data?.devAddress;
  const { data } = usePoll(() => (dev ? source.walletTrades(dev) : Promise.resolve(undefined)), POLL_MS, [dev]);
  const seen = useRef(new Set<string>());
  useEffect(() => {
    if (!data) return;
    const since = Date.now() / 1000 - DEV_SELL_WINDOW_SECS;
    // shortcut: plain toast until #83 lands store/alerts pushAlert("dev_sell"); switch then.
    for (const t of devSells(data.rows, mint, since, seen.current)) {
      seen.current.add(t.tx);
      toast.warning(`Dev sold ${formatCompactUsd(t.usd)} of ${shortKey(mint)}`);
    }
  }, [data, mint]);
}

function View({ market }: { config: Config; market: MarketRef }) {
  const mint = market.symbol;
  const now = useNow();
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  useDevWatch(mint);
  const traders = usePoll(() => source.topTraders(mint), POLL_MS, [mint, attempt]);
  const wallets = (traders.data ?? []).slice(0, WATCHED).map((t) => t.address);
  const trades = usePoll(() => Promise.all(wallets.map((w) => source.walletTrades(w).then((p) => p.rows))), POLL_MS, [mint, wallets.join()]);

  const { data, error } = traders;
  if (!data) {
    if (!error) return <WidgetLoading />;
    if (error.code === "not_found") return <WidgetEmpty message={cgErrorCopy(error)} />;
    return <WidgetError message={cgErrorCopy(error)} onRetry={retry} />;
  }
  if (data.length === 0) return <WidgetEmpty message="No top traders. CoinGecko leaves out pools, bots and program accounts." />;
  const recent = tradesOf(trades.data ?? [], mint);
  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <table className="w-full">
        <thead className="text-muted-foreground">
          <tr>
            <th className="px-3 py-1 text-left font-normal">Trader</th>
            <th className="px-3 py-1 text-right font-normal">Realized</th>
            <th className="px-3 py-1 text-right font-normal">Unrealized</th>
            <th className="px-3 py-1 text-right font-normal">Buys/Sells</th>
          </tr>
        </thead>
        <tbody>
          {data.map((t) => (
            <tr key={t.address} className="border-t border-line/50">
              <td className="px-3 py-1 font-mono">{t.label ?? shortKey(t.address)}</td>
              <td className={cn("px-3 py-1 text-right font-mono tabular-nums", t.realizedPnlUsd < 0 ? "text-neg" : "text-pos")}>{formatCompactUsd(t.realizedPnlUsd)}</td>
              <td className="px-3 py-1 text-right font-mono tabular-nums">{formatCompactUsd(t.unrealizedPnlUsd)}</td>
              <td className="px-3 py-1 text-right font-mono text-muted-foreground tabular-nums">
                {t.buys}/{t.sells}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="border-t border-line px-3 pt-2 pb-1 text-muted-foreground">Recent trades, top {WATCHED}</div>
      {recent.length === 0 ? (
        <p className="px-3 py-1 text-muted-foreground">{trades.error ? cgErrorCopy(trades.error) : trades.data ? "None recently." : "Loading…"}</p>
      ) : (
        recent.map((t) => (
          <div key={t.tx} className="flex items-center gap-2 px-3 py-1">
            <span className={cn("w-[4ch] capitalize", t.kind === "buy" ? "text-pos" : "text-neg")}>{t.kind}</span>
            <span className="flex-1 font-mono tabular-nums">{formatCompactUsd(t.usd)}</span>
            <span className="font-mono text-muted-foreground tabular-nums">{formatTimeAgo(t.at * 1000, now)}</span>
          </div>
        ))
      )}
    </div>
  );
}

const smartMoney: WidgetModule<Config> = {
  type: "smart-money",
  title: "Smart money",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Top traders of the linked token and their recent trades. Alerts when the dev sells.</p>,
  View,
  group: "Market data",
  usesMarket: true,
  marketKind: "spot",
  dataBy: "coingecko",
};

export default smartMoney;
