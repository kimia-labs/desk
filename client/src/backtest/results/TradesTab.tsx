import { useEffect, useRef } from "react";
import { Vela, type TimelineMark } from "@luxalgo/vela";
import type { BacktestResult, BtStats, BtTrade, RunSpec } from "@/gen";
import { formatNumber, formatPct, formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { NEG, MUTED, POS, UP, WARN } from "@/widgets/chart/colors";
import { PROVIDER, deskProvider, toSymbol } from "@/widgets/chart/provider";
import { TIMEFRAMES } from "@/widgets/chart/chartConfig";
import { INTERVAL_S, marketShort, outcomeOf } from "../math";
import { MarketLogo } from "../MarketLogo";
import { useBacktest } from "../useBacktest";
import { Card } from "./Card";

/** Trades tab: candles with entry/exit marks, the trades table, every stat, the strategy log. */
export function TradesTab({ spec, result }: { spec: RunSpec; result: BacktestResult }) {
  return (
    <>
      <Card
        title={
          <span className="flex items-center gap-2">
            <MarketLogo id={spec.markets[0]} size={18} withVenue /> {marketShort(spec.markets[0])}
          </span>
        }
        caption={`${result.trades.length} trades marked`}
      >
        <TradesChart spec={spec} trades={result.trades} />
      </Card>
      <Card title="Stats">
        <StatsGrid stats={result.stats} />
      </Card>
      <Card title="Trades" caption={result.trades.length > TABLE_MAX ? `Last ${TABLE_MAX}` : undefined}>
        <TradesTable trades={result.trades} />
      </Card>
      <Log />
    </>
  );
}

// ---------- chart ----------

const LINE = "#353637";
const FONT = '"Figtree Variable", system-ui, sans-serif';
const THEME = { background: "#212223" /* panel, as the desk chart */, textColor: MUTED, gridColor: LINE, borderColor: LINE, upColor: POS, downColor: NEG, fontFamily: FONT };
const GROUP = "trades";
const timeframeOf = (interval: string) => TIMEFRAMES.find((t) => t.label.toLowerCase() === interval.toLowerCase())?.value ?? "60";

function tradeMarks(trades: BtTrade[]): TimelineMark[] {
  return trades.flatMap((t, i) => {
    const color = outcomeColor(t);
    const side = t.side === "long" ? "Long" : "Short";
    const entry: TimelineMark = {
      id: `e${i}`,
      time: t.entryTime * 1000,
      group: GROUP,
      glyph: { color: UP, letter: t.side === "long" ? "L" : "S" },
      tooltip: `${side} entry ${formatNumber(t.entryPrice, 2)}`,
    };
    if (t.exitTime === undefined) return [entry];
    return [
      entry,
      {
        id: `x${i}`,
        time: t.exitTime * 1000,
        group: GROUP,
        glyph: { color, letter: t.liquidated ? "!" : "X" },
        tooltip: `${side} ${t.liquidated ? "liquidated" : "exit"} ${formatNumber(t.exitPrice ?? 0, 2)} · ${formatSignedUsd(t.pnl)}`,
      },
    ];
  });
}

/** Most trade lines drawn (newest kept); the lane marks still show every trade. */
const MAX_LINES = 300;
/** The run's bars plus a little lead-in, capped at what one candle request returns. */
const barsFor = (spec: RunSpec) => Math.min(Math.ceil((spec.to - spec.from) / ((INTERVAL_S as Record<string, number>)[spec.interval] ?? 3600)) + 20, 9_000);

const outcomeColor = (t: BtTrade) => {
  const out = outcomeOf(t);
  return out === "liquidated" ? WARN : out === "open" ? MUTED : t.pnl > 0 ? POS : NEG;
};

/** Entry → exit at the fill prices, coloured by outcome; locked so the user can't drag them. */
function drawTradeLines(chart: Vela, trades: BtTrade[]) {
  if (!chart.drawings.supported) return;
  for (const t of trades.filter((t) => t.exitTime !== undefined).slice(-MAX_LINES)) {
    const line = chart.drawings.add("trendline", {
      anchors: [
        { time: t.entryTime * 1000, price: t.entryPrice },
        { time: t.exitTime! * 1000, price: t.exitPrice ?? t.entryPrice },
      ],
      style: { lineColor: outcomeColor(t), lineWidth: 2, lineStyle: "solid" },
    });
    if (line) chart.drawings.lock(line.id, true);
  }
}

function TradesChart({ spec, trades }: { spec: RunSpec; trades: BtTrade[] }) {
  const el = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const chart = new Vela(el.current!, {
      symbol: toSymbol(spec.markets[0]),
      timeframe: timeframeOf(spec.interval),
      priceStyle: "candles",
      bars: barsFor(spec),
      visibleRange: { from: spec.from * 1000, to: spec.to * 1000 },
      live: false,
      volume: false,
      drawings: { toolbar: false },
      theme: THEME,
      upColor: POS,
      downColor: NEG,
    });
    void chart.data.registerProvider(PROVIDER, deskProvider);
    let alive = true;
    void chart.ready().then(() => {
      if (!alive) return;
      chart.renderer.set({ countdown: false, indicatorValues: false });
      chart.marks.defineGroup({ id: GROUP, label: "Trades" });
      chart.marks.set(tradeMarks(trades));
      drawTradeLines(chart, trades);
      chart.setVisibleRange({ from: spec.from * 1000, to: spec.to * 1000 });
    });
    return () => {
      alive = false;
      chart.destroy();
    };
  }, [spec, trades]);
  return <div ref={el} className="h-72 overflow-hidden rounded-control [&_.vela-attribution]:opacity-40!" aria-label={`${marketShort(spec.markets[0])} candles with trades`} role="img" />;
}

// ---------- stats ----------

const ratio = (v?: number) => (v === undefined || v === null ? "—" : formatNumber(v, 2));
const frac = (v?: number) => (v === undefined || v === null ? "—" : formatPct(v, 1));

function StatsGrid({ stats: s }: { stats: BtStats }) {
  const items: [string, string, number?][] = [
    ["Net PnL", formatSignedUsd(s.netPnl), s.netPnl],
    ["Return", formatPct(s.returnPct, 1), s.returnPct],
    ["CAGR", frac(s.cagr), s.cagr],
    ["Max drawdown", s.maxDrawdown ? formatPct(-s.maxDrawdown, 1) : "0%", -s.maxDrawdown],
    ["Sharpe", ratio(s.sharpe)],
    ["Sortino", ratio(s.sortino)],
    ["Win rate", s.winRate === undefined || s.winRate === null ? "—" : `${formatNumber(s.winRate * 100, 0)}%`],
    ["Profit factor", ratio(s.profitFactor)],
    ["Trades", formatNumber(s.trades, 0)],
    ["Fees", formatUsd(-s.fees)],
    ["Funding", formatSignedUsd(s.funding), s.funding],
    ["Exposure", `${formatNumber(s.exposure * 100, 0)}%`],
  ];
  return (
    <dl className="grid grid-cols-3 gap-x-4 gap-y-3">
      {items.map(([label, value, sign]) => (
        <div key={label}>
          <dt className="text-[11px] text-faint">{label}</dt>
          <dd className={cn("tabular-nums text-[14px]", sign === undefined || sign === null || sign === 0 ? "text-foreground" : sign > 0 ? "text-pos" : "text-neg")}>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

// ---------- table ----------

const TABLE_MAX = 500;
const when = (s: number) => new Date(s * 1000).toLocaleString("en-US", { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });

function TradesTable({ trades }: { trades: BtTrade[] }) {
  if (!trades.length) return <p className="text-[12px] text-muted-foreground">No trades in this run.</p>;
  const rows = trades.slice(-TABLE_MAX).reverse();
  return (
    <div className="-mx-1 max-h-96 overflow-auto">
      <table className="w-full text-[12px]">
        <thead className="sticky top-0 bg-panel text-left text-[11px] text-faint">
          <tr>
            <th className="px-1 py-1 font-normal">Side</th>
            <th className="px-1 py-1 font-normal">Entry</th>
            <th className="px-1 py-1 font-normal">Exit</th>
            <th className="px-1 py-1 text-right font-normal">PnL</th>
            <th className="px-1 py-1 text-right font-normal">Fees</th>
            <th className="px-1 py-1 text-right font-normal">Funding</th>
          </tr>
        </thead>
        <tbody className="tabular-nums">
          {rows.map((t, i) => (
            <tr key={i} className="border-t border-line align-top">
              <td className={cn("px-1 py-1.5 font-sans", t.side === "long" ? "text-pos" : "text-neg")}>
                {t.side === "long" ? "Long" : "Short"} <span className="text-faint">{formatNumber(t.size, 4)}</span>
              </td>
              <td className="px-1 py-1.5">
                {formatNumber(t.entryPrice, 2)}
                <div className="text-[11px] text-faint">{when(t.entryTime)}</div>
              </td>
              <td className="px-1 py-1.5">
                {t.exitTime === undefined ? (
                  <span className="rounded-full bg-panel-2 px-1.5 font-sans text-[11px] text-muted-foreground">open</span>
                ) : (
                  <>
                    {formatNumber(t.exitPrice ?? 0, 2)}
                    {t.liquidated && <span className="ml-1 rounded-full bg-warn/15 px-1.5 font-sans text-[11px] text-warn">liq</span>}
                    <div className="text-[11px] text-faint">{when(t.exitTime)}</div>
                  </>
                )}
              </td>
              <td className={cn("px-1 py-1.5 text-right", t.pnl >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(t.pnl)}</td>
              <td className="px-1 py-1.5 text-right text-muted-foreground">{formatUsd(t.fees)}</td>
              <td className={cn("px-1 py-1.5 text-right", t.funding >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(t.funding)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

// ---------- log ----------

function Log() {
  const logs = useBacktest((s) => s.logs);
  return (
    <details className="rounded-panel bg-panel ring-1 ring-line">
      <summary className="cursor-pointer px-4 py-3 text-[14px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring">
        Strategy log <span className="text-faint">{logs.length}</span>
      </summary>
      <pre className="max-h-72 overflow-auto px-4 pb-4 font-mono text-[11px] whitespace-pre-wrap text-muted-foreground select-text">
        {logs.length ? logs.join("\n") : "No print() output from the latest run."}
      </pre>
    </details>
  );
}
