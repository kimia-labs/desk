import type { PoolWindow } from "@/model";
import { formatCompactUsd } from "@/lib/format";
import { band, flow } from "./flow";

const W = 300;
const H = 110;
const MID = H / 2;
/** outer layers of each side, widest first: [height share, opacity] */
const LAYERS = [
  [1, 0.2],
  [0.7, 0.35],
  [0.4, 0.9],
] as const;

/** Trading pace narrowing or widening toward now: buys above the line, sells below. */
export function FlowChart({ windows }: { windows: PoolWindow[] }) {
  const f = flow(windows);
  const max = Math.max(...f.flatMap((p) => [p.buy, p.sell]));
  if (f.length < 2 || !max) return null;
  // columns are centred over their labels; the band runs on to both edges
  const xs = [0, ...f.map((_, i) => ((i + 0.5) * W) / f.length), W];
  const ends = <T,>(v: T[]) => [v[0], ...v, v[v.length - 1]];
  const side = (key: "buy" | "sell", share: number) => ends(f.map((p) => MID + (key === "buy" ? -1 : 1) * (p[key] / max) * share * (MID - 2)));
  const labels = (key: "buy" | "sell") => (
    <div className="flex text-center text-[11px] tabular-nums">
      {f.map((p) => (
        <span key={p.window} className={`flex-1 ${key === "buy" ? "text-pos" : "text-neg"}`}>
          {formatCompactUsd(p[key])}
        </span>
      ))}
    </div>
  );
  return (
    <figure className="flex flex-col gap-1">
      <figcaption className="flex justify-between text-[11px] text-muted-foreground">
        <span>USD per hour</span>
        <span>Buys above, sells below</span>
      </figcaption>
      {labels("buy")}
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="h-28 w-full" aria-hidden>
        {(["buy", "sell"] as const).flatMap((key) =>
          LAYERS.map(([share, opacity]) => <path key={key + share} d={band(xs, side(key, share), MID)} fill={`var(--color-${key === "buy" ? "pos" : "neg"})`} fillOpacity={opacity} />),
        )}
        {f.map((p, i) => (
          <line key={p.window} x1={xs[i + 1]} x2={xs[i + 1]} y1={0} y2={H} stroke="var(--color-line)" vectorEffect="non-scaling-stroke" />
        ))}
      </svg>
      {labels("sell")}
      <div className="flex text-center text-[11px] text-muted-foreground uppercase" aria-hidden>
        {f.map((p) => (
          <span key={p.window} className="flex-1">
            {p.window}
          </span>
        ))}
      </div>
    </figure>
  );
}
