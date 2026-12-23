import { OwnAddressNote } from "@/components/CoinGecko";
import { TokenIcon } from "@/components/TokenIcon";
import { CoinIcon } from "@/components/market";
import { useMemo, useState, type ReactNode } from "react";
import { NumericInput } from "@/components/ui/numeric-input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { WalletGate, WidgetEmpty, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatNumber, formatSignedUsd, formatUsd } from "@/lib/format";
import {
  PRESETS,
  assetShock,
  concentration,
  exposureKey,
  exposures,
  fetchSeries,
  historicalVar,
  predictionMaxLoss,
  stress,
  type Exposure,
  type Shock,
} from "@/lib/risk";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { VENUE_LABEL } from "@/model";
import { useAccount, useDesk } from "@/store/account";
import { marketById } from "@/store/market";
import { useSettings } from "@/store/settings";
import type { WidgetModule } from "@/widgets/types";

const MASK = "••••";
const CUSTOM = "custom";
/** shortcut: coin-id lookups for the 20 largest holdings only, raise if wallets hold more that matter */
const LOOKUP_CAP = 20;

async function loadWallet(pubkey: string) {
  const [holdings, lp] = await Promise.all([source.walletHoldings(pubkey), source.lpPositions().catch(() => [])]);
  const pools = lp.length ? await source.pools(lp.map((p) => p.pool)) : [];
  const top = [...holdings.rows].sort((a, b) => (b.valueUsd ?? 0) - (a.valueUsd ?? 0)).slice(0, LOOKUP_CAP);
  const overviews = await Promise.allSettled(top.map((h) => source.tokenOverview(h.mint)));
  const listed = new Set(overviews.flatMap((o, i) => (o.status === "fulfilled" && o.value.coinId ? [top[i].mint] : [])));
  return { holdings, lp, pools, listed };
}

function useMoney() {
  const hide = useSettings((s) => s.hideBalances);
  return (usd: number, signed = false) => (hide ? MASK : signed ? formatSignedUsd(usd) : formatUsd(usd));
}

/** Shared by the board widget and the portfolio page's Risk section. */
export function RiskOverview() {
  const desk = useDesk();
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const wallet = usePoll(() => (pubkey ? loadWallet(pubkey) : Promise.resolve(undefined)), 300_000, [pubkey]);
  const exps = useMemo(() => exposures({ desk, ...wallet.data }), [desk, wallet.data]);
  const keys = exps.map((e) => exposureKey(e.market)).sort().join(",");
  const series = usePoll(() => fetchSeries(exps), 600_000, [keys]);
  const report = useMemo(() => series.data && historicalVar(exps, series.data, Date.now() / 1000), [exps, series.data]);
  const maxLoss = predictionMaxLoss(desk);
  const money = useMoney();

  if (wallet.loading) return <WidgetLoading />;
  if (exps.length === 0 && maxLoss === 0)
    return (
      <div className="flex h-full flex-col">
        <WidgetEmpty message="No positions or holdings to measure." />
        {pubkey && <OwnAddressNote className="p-2" />}
      </div>
    );
  const { net, gross, top, hhi } = concentration(exps);
  return (
    <div className="flex h-full flex-col gap-3 overflow-auto p-3 text-[12px]">
      {wallet.error && <p role="alert" className="text-warn">Spot and LP left out: {cgErrorCopy(wallet.error)}</p>}
      <Block title="Value at risk (1 day)">
        {!report ? (
          <WidgetLoading rows={2} />
        ) : (
          <>
            <dl className="grid grid-cols-3 gap-2">
              <Stat label="VaR 95%" value={money(report.var95)} big />
              <Stat label="VaR 99%" value={money(report.var99)} big />
              <Stat label="ES 95%" value={money(report.es95)} big />
            </dl>
            <p className="text-muted-foreground">
              VaR covers {formatNumber(report.grossUsd ? (report.coveredUsd / report.grossUsd) * 100 : 100, 0)}% of gross · {report.scenarios} scenarios
            </p>
            {report.notEstimated.length > 0 && (
              <ExposureList title="Not estimated (short history)" rows={report.notEstimated} money={money} />
            )}
          </>
        )}
      </Block>
      <Block title="Exposure">
        <dl className="grid grid-cols-4 gap-2">
          <Stat label="Net" value={money(net, true)} />
          <Stat label="Gross" value={money(gross)} />
          <Stat label="Top asset" value={`${formatNumber(top * 100, 0)}%`} />
          <Stat label="HHI" value={formatNumber(hhi, 2)} />
        </dl>
        <ExposureList rows={exps} money={money} />
        {maxLoss > 0 && (
          <dl>
            <Stat label="Predictions max loss" value={money(maxLoss)} />
          </dl>
        )}
      </Block>
      <StressBlock exps={exps} listed={wallet.data?.listed} money={money} />
      {pubkey && <OwnAddressNote />}
    </div>
  );
}

function StressBlock({ exps, listed, money }: { exps: Exposure[]; listed?: Set<string>; money: ReturnType<typeof useMoney> }) {
  const desk = useDesk();
  const presets = useMemo(() => PRESETS(listed ?? new Set()), [listed]);
  const assets = [...new Set(exps.map((e) => (e.label ?? e.market.symbol).toUpperCase()))];
  const [choice, setChoice] = useState(presets[0].label);
  const [asset, setAsset] = useState("");
  const [pct, setPct] = useState("-10");
  const shock: Shock = choice === CUSTOM ? assetShock(asset, Number(pct) / 100 || 0) : presets.find((p) => p.label === choice)!.shock;
  const maint = (m: Exposure["market"]) => marketById(`${m.venue}:${m.symbol}`)?.costs?.maintMargin ?? 0;
  const r = stress(desk, exps, shock, maint);
  return (
    <Block title="Stress (cross margin)">
      <div className="flex flex-wrap items-center gap-2">
        <Select value={choice} onValueChange={setChoice}>
          <SelectTrigger size="sm" aria-label="Scenario" className="w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {presets.map((p) => (
              <SelectItem key={p.label} value={p.label}>
                {p.label}
              </SelectItem>
            ))}
            <SelectItem value={CUSTOM}>Custom</SelectItem>
          </SelectContent>
        </Select>
        {choice === CUSTOM && (
          <>
            <Select value={asset} onValueChange={setAsset}>
              <SelectTrigger size="sm" aria-label="Asset" className="w-28">
                <SelectValue placeholder="Asset" />
              </SelectTrigger>
              <SelectContent>
                {assets.map((a) => (
                  <SelectItem key={a} value={a}>
                    {a}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <div className="w-20">
              <NumericInput aria-label="Move %" value={pct} onChange={setPct} allowNegative decimals={1} min={-100} />
            </div>
            <span className="text-muted-foreground">%</span>
          </>
        )}
      </div>
      <dl>
        <Stat label="Shocked P&L" value={money(r.pnl, true)} big />
      </dl>
      {r.predictionMaxLoss > 0 && <p className="text-muted-foreground">Includes predictions max loss {money(r.predictionMaxLoss)}</p>}
      <ul className="flex flex-col gap-1">
        {r.accounts.map((a) => (
          <li key={a.venue} className="flex justify-between">
            <span>
              {VENUE_LABEL[a.venue]} {a.liquidated && <span className="font-medium text-neg">liquidated</span>}
            </span>
            <span className="tabular-nums">{money(a.pnl, true)}</span>
          </li>
        ))}
      </ul>
    </Block>
  );
}

function ExposureList({ title, rows, money }: { title?: string; rows: Exposure[]; money: ReturnType<typeof useMoney> }) {
  return (
    <div className="flex flex-col gap-1">
      {title && <span className="text-muted-foreground">{title}</span>}
      <ul className="flex flex-col gap-0.5">
        {[...rows]
          .sort((a, b) => Math.abs(b.usd) - Math.abs(a.usd))
          .map((e) => (
            <li key={exposureKey(e.market)} className="flex justify-between">
              <span>
                {e.market.venue === "solana" ? (
                  <TokenIcon mint={e.market.symbol} symbol={e.label ?? e.market.symbol} />
                ) : e.market.venue !== "jupiter_predict" ? (
                  <CoinIcon symbol={e.market.symbol} size={16} className="mr-1.5 inline-flex align-middle" />
                ) : null}
                {e.label ?? e.market.symbol} <span className="text-muted-foreground">{e.market.venue === "merged" ? "" : VENUE_LABEL[e.market.venue]}</span>
              </span>
              <span className="tabular-nums">{money(e.usd, true)}</span>
            </li>
          ))}
      </ul>
    </div>
  );
}

function Block({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-2 rounded-control bg-panel-2/50 p-3">
      <h3 className="font-medium">{title}</h3>
      {children}
    </section>
  );
}

function Stat({ label, value, big }: { label: string; value: string; big?: boolean }) {
  return (
    <div className="flex flex-col">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className={cn("tabular-nums", big && "text-[15px] font-medium")}>{value}</dd>
    </div>
  );
}

const riskOverview: WidgetModule<Record<string, never>> = {
  type: "risk-overview",
  title: "Risk overview",
  group: "Your activity",
  usesMarket: false,
  dataBy: "coingecko",
  defaultConfig: {},
  defaultSize: { w: 4, h: 14 },
  minSize: { w: 3, h: 8 },
  Settings: () => <p className="text-[12px] text-muted-foreground">1-day historical VaR, exposure and stress tests across venues and wallet.</p>,
  View: () => (
    <WalletGate action="see your risk">
      <RiskOverview />
    </WalletGate>
  ),
};

export default riskOverview;
