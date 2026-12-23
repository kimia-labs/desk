import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { WidgetEmpty, WidgetLoading, cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatPct } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { ExchangeLogo } from "@/components/market";
import { VENUE_LABEL, type DerivSnapshot, type DerivTicker, type MarketRef, type Venue } from "@/model";
import type { WidgetModule } from "@/widgets/types";
import { DEFAULT_SPLIT_APR, fundingRows, intervalLabel, splitApr } from "./funding";

type Config = { market?: MarketRef; splitApr?: number };

/** Server shares one snapshot for ~2 min, so polling faster buys nothing. */
const DERIV_MS = 60_000;
const HISTORY_MS = 300_000;
const HISTORY_SECS = 7 * 86_400;
const th = "px-2 py-1.5 font-normal text-muted-foreground";
const num = "px-2 text-right tabular-nums";

const keyOf = (t: DerivTicker) => `${t.exchange}:${t.symbol}`;

function View({ config, market }: { config: Config; market: MarketRef }) {
  const threshold = config.splitApr ?? DEFAULT_SPLIT_APR;
  const deriv = usePoll(() => source.derivatives(), DERIV_MS, []);
  const rows = fundingRows(deriv.data ?? [], market.symbol);
  const split = splitApr(rows);
  const [picked, setPicked] = useState<string>();
  const selected = rows.find((r) => keyOf(r) === picked) ?? rows[0];

  const alerted = useRef<string | null>(null);
  useEffect(() => {
    // shortcut: plain toast until #83 lands store/alerts pushAlert("funding"); switch then.
    if (split === undefined || split < threshold) alerted.current = null;
    else if (alerted.current !== market.symbol) {
      alerted.current = market.symbol;
      toast.warning(`${market.symbol} funding split ${formatPct(split)} APR across venues`);
    }
  }, [split, threshold, market.symbol]);

  if (deriv.loading) return <WidgetLoading />;
  if (!deriv.data) return <WidgetEmpty message={cgErrorCopy(deriv.error!)} />;
  if (rows.length === 0) return <WidgetEmpty message={`No perps for ${market.symbol}.`} />;

  return (
    <div className="flex h-full flex-col overflow-auto text-[12px]">
      <table className="w-full">
        <thead className="sticky top-0 border-b border-line bg-panel">
          <tr>
            <th className={cn(th, "text-left")}>Venue</th>
            <th className={cn(th, "text-right")}>Rate</th>
            <th className={cn(th, "text-right")}>Interval</th>
            <th className={cn(th, "text-right")}>APR</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr
              key={keyOf(r)}
              tabIndex={0}
              aria-selected={r === selected}
              onClick={() => setPicked(keyOf(r))}
              onKeyDown={(e) => e.key === "Enter" && setPicked(keyOf(r))}
              className={cn("h-[var(--row-h)] cursor-pointer border-b border-line/50", r === selected && "bg-panel-2")}
            >
              <td className="truncate px-2">
                <ExchangeLogo exchange={r.exchange} className="mr-1.5 inline-flex align-[-2px]" />
                {VENUE_LABEL[r.exchange as Venue] ?? r.exchange} · <span className="text-muted-foreground">{r.symbol}</span>
              </td>
              <td className={num}>{r.fundingRate === undefined ? "–" : formatPct(r.fundingRate, 4)}</td>
              <td className={cn(num, r.intervalSource !== "table" && "text-muted-foreground")}>{intervalLabel(r)}</td>
              <td className={cn(num, r.fundingApr !== undefined && (r.fundingApr >= 0 ? "text-pos" : "text-neg"))}>
                {r.fundingApr === undefined ? "–" : formatPct(r.fundingApr)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="px-2 py-1.5 text-[11px] text-muted-foreground">
        Split <span className={cn("tabular-nums", split !== undefined && split >= threshold ? "text-warn" : "text-foreground")}>{split === undefined ? "–" : formatPct(split)}</span>{" "}
        APR (alert ≥ {formatPct(threshold, 0)}; assumed intervals excluded) · positive = longs pay
      </p>
      {selected && <History row={selected} />}
    </div>
  );
}

function History({ row }: { row: DerivTicker }) {
  const history = usePoll(
    () => {
      const to = Math.floor(Date.now() / 1000);
      return source.derivHistory(row.exchange, row.symbol, to - HISTORY_SECS, to);
    },
    HISTORY_MS,
    [row.exchange, row.symbol],
  );
  const points = history.data?.filter((s): s is DerivSnapshot & { fundingApr: number } => s.fundingApr !== undefined) ?? [];
  return (
    <div className="px-2 pb-2">
      <p className="text-[11px] text-muted-foreground">
        7d APR · {row.exchange} {row.symbol}
      </p>
      {points.length > 1 ? (
        <Sparkline values={points.map((p) => p.fundingApr)} />
      ) : (
        <p className="py-2 text-[11px] text-muted-foreground">{history.loading ? "Loading…" : history.error ? cgErrorCopy(history.error) : "No recorded history yet."}</p>
      )}
    </div>
  );
}

function Sparkline({ values }: { values: number[] }) {
  const min = Math.min(0, ...values);
  const span = Math.max(...values, 0) - min || 1;
  const y = (v: number) => 40 - ((v - min) / span) * 40;
  const path = values.map((v, i) => `${(i / (values.length - 1)) * 100},${y(v)}`).join(" ");
  return (
    <svg viewBox="0 0 100 40" preserveAspectRatio="none" className="h-12 w-full" role="img" aria-label="Funding APR, last 7 days">
      <line x1="0" x2="100" y1={y(0)} y2={y(0)} className="stroke-line" strokeWidth="0.5" vectorEffect="non-scaling-stroke" />
      <polyline points={path} fill="none" className="stroke-primary" strokeWidth="1.5" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const [pct, setPct] = useState(String((config.splitApr ?? DEFAULT_SPLIT_APR) * 100));
  return (
    <div className="flex flex-col gap-1.5 text-[12px]">
      <Label htmlFor="funding-split">Alert when the APR split reaches (%)</Label>
      <NumericInput
        id="funding-split"
        decimals={1}
        min={1}
        value={pct}
        onChange={(v) => {
          setPct(v);
          if (Number(v) >= 1) onChange({ ...config, splitApr: Number(v) / 100 });
        }}
      />
      <p className="text-muted-foreground">Follows the linked coin across every CoinGecko perp venue.</p>
    </div>
  );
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
  dataBy: "coingecko",
  supports: (m) => (m.kind === "perp" ? true : "Perps only"),
};

export default funding;
