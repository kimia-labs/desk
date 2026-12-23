import { useMemo, useState } from "react";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { CoinIcon } from "@/components/market";
import { source } from "@/data/source";
import { formatPct } from "@/lib/format";
import { useBox } from "@/lib/useBox";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import type { Market, MarketRef } from "@/model";
import { findMarket, useMarket } from "@/store/market";
import { compareLines, smoothPath, thin, type Line } from "./lines";

const DAYS = 7;
const POLL_MS = 300_000;
const COLOURS = ["#f5a524", "#8ab4ff", "#c792ea", "#5eead4", "#fdfdfd", "#ff8fab", "#d4e157", "#ffab91"];
/** One drawn point per 4 hours. */
const STEP = 4;
/** Flat enough that small moves don't look like crashes in a tall widget. */
const HEIGHT_PER_WIDTH = 0.55;
const MAX_HEIGHT_SHARE = 0.6;
const PAD = 6;

/** The watchlist's perps over 7 days, all starting at 0%, best first below. Pointing at a row picks out its line. */
export function Compare({ refs }: { refs: MarketRef[] }) {
  useMarket((s) => s.markets); // re-resolve once markets load
  const markets = refs.slice(0, COLOURS.length).flatMap((ref) => findMarket(ref) ?? []);
  const { data } = usePoll(() => history(markets), POLL_MS, [markets.map((m) => m.id).join()]);
  const lines = useMemo(() => data && compareLines(data), [data]);
  const [picked, setPicked] = useState<string | null>(null);
  const [ref, box] = useBox<HTMLDivElement>();

  const colourOf = (id: string) => COLOURS[Math.max(0, markets.findIndex((m) => m.id === id))];
  const missing = lines ? markets.filter((m) => !lines.some((l) => l.id === m.id)).map((m) => m.symbol) : [];
  const notes = [refs.length > COLOURS.length && `First ${COLOURS.length} shown`, missing.length > 0 && `No history: ${missing.join(", ")}`].filter(Boolean);
  const height = Math.min(box.w * HEIGHT_PER_WIDTH, box.h * MAX_HEIGHT_SHARE);

  return (
    <div ref={ref} className="flex h-full flex-col overflow-hidden pt-2">
      {!lines ? (
        <WidgetLoading />
      ) : lines.length === 0 ? (
        <WidgetEmpty message="No price history yet." />
      ) : (
        <>
          {height > 0 && <Plot lines={lines} w={box.w} h={height} picked={picked} colourOf={colourOf} />}
          <p className="shrink-0 px-3 pt-1 pb-2 text-[11px] text-faint">{[`Last ${DAYS} days`, ...notes].join(" · ")}</p>
          <ul className="min-h-0 flex-1 overflow-y-auto border-t border-line py-1" onPointerLeave={() => setPicked(null)}>
            {lines.map((l) => (
              <li key={l.id} onPointerEnter={() => setPicked(l.id)} className={cn("flex h-[var(--row-h)] items-center gap-2 px-3 text-[12px]", picked === l.id && "bg-panel-2")}>
                <span className="h-3.5 w-1 shrink-0 rounded-full" style={{ background: colourOf(l.id) }} aria-hidden />
                <CoinIcon symbol={l.label} size={18} />
                <span className="min-w-0 flex-1 truncate font-medium">{l.label}</span>
                <span className={cn("tabular-nums", l.last >= 0 ? "text-pos" : "text-neg")}>{formatPct(l.last, 1)}</span>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

/** One failed market must not hide the others. */
async function history(markets: Market[]) {
  const now = Math.floor(Date.now() / 1000);
  const replies = await Promise.allSettled(markets.map((m) => source.candles(m.venue, m.symbol, "1h", now - DAYS * 86_400, now)));
  return replies.map((r, i) => ({ id: markets[i].id, label: markets[i].symbol, candles: r.status === "fulfilled" ? r.value : [] }));
}

type PlotProps = { lines: Line[]; w: number; h: number; picked: string | null; colourOf: (id: string) => string };

function Plot({ lines, w, h, picked, colourOf }: PlotProps) {
  const drawn = lines.map((l) => ({ ...l, points: thin(l.points, STEP) }));
  const points = drawn.flatMap((l) => l.points);
  const times = points.map((p) => p.time);
  const [from, to] = [Math.min(...times), Math.max(...times)];
  const lo = Math.min(...points.map((p) => p.change));
  const hi = Math.max(...points.map((p) => p.change));
  const x = (t: number) => PAD * 2 + ((t - from) / (to - from || 1)) * (w - PAD * 4);
  const y = (v: number) => PAD + ((hi - v) / (hi - lo || 1)) * (h - PAD * 2);

  return (
    <svg width={w} height={h} className="shrink-0" role="img" aria-label={`Change over ${DAYS} days, listed below`}>
      <line x1={PAD * 2} x2={w - PAD * 2} y1={y(0)} y2={y(0)} stroke="var(--color-line)" strokeDasharray="2 4" />
      {drawn.map((l) => {
        const at = l.points.map((p) => ({ x: x(p.time), y: y(p.change) }));
        const end = at[at.length - 1];
        return (
          <g key={l.id} stroke={colourOf(l.id)} opacity={picked && picked !== l.id ? 0.2 : 1} className="transition-opacity duration-150">
            <path d={smoothPath(at)} fill="none" strokeWidth={picked === l.id ? 2.25 : 1.5} strokeLinecap="round" strokeLinejoin="round" />
            <circle cx={end.x} cy={end.y} r={2.5} fill={colourOf(l.id)} stroke="none" />
          </g>
        );
      })}
    </svg>
  );
}
