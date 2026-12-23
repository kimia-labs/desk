import { useMemo, useReducer } from "react";
import { WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatPct } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { STRIKES, volGrid, type VolRow } from "./volGrid";

const POLL_MS = 300_000;
/** Deribit lists enough strikes for these only (options.rs has the same list). */
const COINS = ["BTC", "ETH"];

export function VolSurface({ coin }: { coin: string }) {
  if (!COINS.includes(coin)) return <WidgetEmpty message="Options volatility covers BTC and ETH only." />;
  return <Loaded coin={coin} />;
}

function Loaded({ coin }: { coin: string }) {
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);
  const { data, error } = usePoll(() => source.impliedVol(coin), POLL_MS, [coin, attempt]);
  const rows = useMemo(() => data && volGrid(data, Date.now()), [data]);
  if (!rows) return error ? <WidgetError message="Options data unavailable." onRetry={retry} /> : <WidgetLoading />;
  if (rows.length < 2) return <WidgetEmpty message="Not enough options listed." />;
  return <Surface coin={coin} rows={rows} />;
}

const W = 540;
const H = 400;

function Surface({ coin, rows }: { coin: string; rows: VolRow[] }) {
  const values = rows.flatMap((r) => r.iv.filter((v) => v !== null));
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const share = (v: number) => (hi > lo ? (v - lo) / (hi - lo) : 0);
  const cols = STRIKES.length - 1;
  const depth = rows.length - 1;
  /** strike → right, expiry → back, volatility → up */
  const point = (i: number, j: number, v: number) => ({ x: 40 + (i / cols) * 320 + (j / depth) * 130, y: 315 - (j / depth) * 95 + (i / cols) * 40 - share(v) * 195 });
  const at = (i: number, j: number, v: number) => Object.values(point(i, j, v)).join();
  const colour = (t: number) =>
    t < 0.5 ? `color-mix(in oklab, var(--color-warn) ${t * 200}%, var(--color-pos))` : `color-mix(in oklab, var(--color-neg) ${(t - 0.5) * 200}%, var(--color-warn))`;
  const money = STRIKES.indexOf(1);

  // back to front, so nearer cells cover farther ones
  const cells = rows.slice(0, -1).flatMap((near, j) =>
    STRIKES.slice(0, -1).flatMap((x, i) => {
      const far = rows[j + 1];
      const [a, b, c, d] = [near.iv[i], near.iv[i + 1], far.iv[i + 1], far.iv[i]];
      if (a === null || b === null || c === null || d === null) return [];
      return [{ j, key: `${i},${j}`, x, near, a, points: [at(i, j, a), at(i + 1, j, b), at(i + 1, j + 1, c), at(i, j + 1, d)].join(" "), t: share((a + b + c + d) / 4) }];
    }),
  ).sort((p, q) => q.j - p.j);

  return (
    <div className="flex h-full flex-col gap-1 p-3 text-[11px] text-muted-foreground">
      <div className="flex shrink-0 flex-wrap justify-between gap-x-3 tabular-nums">
        <span>
          {coin} implied volatility: <span className="text-pos">{formatPct(lo, 0).replace("+", "")}</span> to <span className="text-neg">{formatPct(hi, 0).replace("+", "")}</span>
        </span>
        <span>White line = today's price</span>
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} className="min-h-0 w-full flex-1" role="img" aria-label={`${coin} implied volatility by strike and expiry`}>
        <polygon points={[at(0, 0, lo), at(cols, 0, lo), at(cols, depth, lo), at(0, depth, lo)].join(" ")} fill="none" stroke="var(--color-line)" />
        {cells.map((c) => (
          <polygon key={c.key} points={c.points} fill={colour(c.t)} fillOpacity={0.85} stroke="var(--color-panel)" strokeWidth={0.7}>
            <title>{`${c.near.expiry}, strike ${Math.round(c.x * 100)}% of price: ${Math.round(c.a * 100)}% volatility`}</title>
          </polygon>
        ))}
        <polyline points={rows.flatMap((r, j) => (r.iv[money] === null ? [] : [at(money, j, r.iv[money])])).join(" ")} fill="none" stroke="var(--color-foreground)" strokeWidth={2} />
        <g fill="currentColor" fontSize={12}>
          {STRIKES.map((x, i) => i % 3 === 0 && (
            <text key={x} {...shift(point(i, 0, lo), 0, 18)} textAnchor="middle">
              {Math.round(x * 100)}%
            </text>
          ))}
          <text x={190} y={H - 12} textAnchor="middle">
            Strike, % of price
          </text>
          {rows.map((r, j) => (
            <text key={r.expiry} {...shift(point(cols, j, lo), 8, 4)}>
              {r.days}d
            </text>
          ))}
        </g>
      </svg>
      <span className="shrink-0">Data by Deribit</span>
    </div>
  );
}

const shift = (p: { x: number; y: number }, dx: number, dy: number) => ({ x: p.x + dx, y: p.y + dy });
