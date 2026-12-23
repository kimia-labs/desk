import type { ReactNode } from "react";
import type { BacktestResult } from "@/gen";
import { formatPct, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { NEG, UP } from "@/widgets/chart/colors";
import { equityDomain, equityMarkers, equityPlot, shortDate } from "../math";
import { Card, useWidth } from "./Card";

const H = 190;
/** px kept free above the curve for pills */
const TOP = 30;
const LINE = "#d4d4d4"; // neutral-300
const GREY_HATCH = "#737373"; // neutral-500
const PILL_HALF_W = 30;

/**
 * The reference's funnel, for equity: Start / Peak / Trough / End columns, the equity band, every
 * drawdown as a hatched flow (the biggest in red), % pills. Compare mode adds a dashed line.
 */
export function EquityCard({ result, compare }: { result: BacktestResult; compare?: BacktestResult }) {
  const [ref, w] = useWidth<HTMLDivElement>();
  const points = result.equity;
  const domain = equityDomain(compare ? [points, compare.equity] : [points]);
  const plot = equityPlot(points, w, H, TOP, domain);
  const other = compare && equityPlot(compare.equity, w, H, TOP, domain, Infinity);
  const markers = equityMarkers(points);
  const start = points[0]?.equity ?? 0;
  const worst = plot?.dips.find((d) => d.worst);
  const at = (i: number) => (plot ? { x: plot.x(i), y: plot.y(points[i].equity) } : { x: 0, y: 0 });
  const peak = markers.find((m) => m.label === "Peak");
  const end = markers.at(-1);

  return (
    <Card title="Equity" caption="Height = equity">
      <div className="grid grid-cols-4 gap-2">
        {markers.map((m, i) => (
          <div key={m.label} className={cn(i === markers.length - 1 && "text-right")}>
            <div className="text-[12px] text-faint">{m.label}</div>
            <div className="tabular-nums text-[15px] text-foreground">{formatUsd(m.equity, 0)}</div>
          </div>
        ))}
      </div>
      <div ref={ref} className="relative" style={{ height: H }}>
        {plot ? (
          <svg width={w} height={H} role="img" aria-label={`Equity from ${formatUsd(start, 0)} to ${formatUsd(end?.equity ?? start, 0)}`} className="block overflow-visible">
            <defs>
              <Hatch id="bt-hatch-neg" color={NEG} />
              <Hatch id="bt-hatch-grey" color={GREY_HATCH} />
            </defs>
            <path d={plot.area} fill="white" fillOpacity={0.07} />
            {plot.dips.map((d, i) => (
              <path
                key={i}
                d={d.d}
                fill={`url(#${d.worst ? "bt-hatch-neg" : "bt-hatch-grey"})`}
                stroke={d.worst ? NEG : GREY_HATCH}
                strokeOpacity={0.7}
                strokeWidth={1}
              />
            ))}
            <path d={plot.line} fill="none" stroke={LINE} strokeWidth={1.5} strokeLinejoin="round" />
            {other && <path d={other.line} fill="none" stroke={UP} strokeWidth={1.5} strokeDasharray="5 4" />}
            {markers.map((m) => {
              const p = at(m.index);
              const x = Math.min(Math.max(p.x, 1.5), w - 1.5);
              return (
                <g key={m.label}>
                  <line x1={x} x2={x} y1={p.y} y2={H} stroke="white" strokeOpacity={0.14} />
                  <rect x={x - 1.5} y={p.y - 9} width={3} height={18} rx={1.5} fill="white" />
                </g>
              );
            })}
          </svg>
        ) : (
          <p className="grid h-full place-items-center text-[12px] text-muted-foreground">{w ? "Not enough equity points to draw." : ""}</p>
        )}
        {plot && peak && peak.index > 0 && <Pill x={at(peak.index).x} y={at(peak.index).y - 20} w={w}>{formatPct(peak.equity / start - 1, 1)}</Pill>}
        {worst && (
          <Pill x={worst.x} y={(worst.peakY + worst.y) / 2} w={w} tone="neg">
            {formatPct(-worst.depth, 1)}
          </Pill>
        )}
        {plot && end && end.index !== peak?.index && (
          <Pill x={w - PILL_HALF_W} y={at(end.index).y - 20} w={w} tone={end.equity >= start ? "pos" : "neg"}>
            {formatPct(end.equity / start - 1, 1)}
          </Pill>
        )}
      </div>
      {points.length > 1 && (
        <div className="flex justify-between tabular-nums text-[11px] text-faint">
          <span>{shortDate(points[0].time)}</span>
          <span>{shortDate(points[points.length - 1].time)}</span>
        </div>
      )}
    </Card>
  );
}

function Hatch({ id, color }: { id: string; color: string }) {
  return (
    <pattern id={id} width={5} height={5} patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
      <rect width={5} height={5} fill={color} fillOpacity={0.12} />
      <line x1={0} y1={0} x2={0} y2={5} stroke={color} strokeWidth={1.4} strokeOpacity={0.85} />
    </pattern>
  );
}

const TONE = {
  plain: "text-foreground ring-white/15",
  pos: "text-pos ring-pos/40",
  neg: "text-neg ring-neg/70",
};

/** % pill centred on (x, y), kept inside the plot. */
function Pill({ x, y, w, tone = "plain", children }: { x: number; y: number; w: number; tone?: keyof typeof TONE; children: ReactNode }) {
  const left = Math.min(Math.max(x, PILL_HALF_W), w - PILL_HALF_W);
  const top = Math.min(Math.max(y, 12), H - 12);
  return (
    <span
      className={cn("absolute -translate-x-1/2 -translate-y-1/2 rounded-full bg-panel-2 px-2 py-0.5 tabular-nums text-[12px] whitespace-nowrap ring-1", TONE[tone])}
      style={{ left, top }}
    >
      {children}
    </span>
  );
}
