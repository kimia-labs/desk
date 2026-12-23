import { WidgetEmpty } from "@/board/WidgetStates";
import { CoinIcon, VenueLogo } from "@/components/market";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { formatCompactUsd, formatPct } from "@/lib/format";
import { useBox } from "@/lib/useBox";
import { VENUE_LABEL, type MarketRef } from "@/model";
import type { Row } from "./rows";
import { bySector } from "./sectors";
import { tileSize, treemap } from "./treemap";

/** 24h change that gets full colour */
const FULL = 0.05;
const LEGEND = [-0.05, -0.03, -0.01, 0.01, 0.03, 0.05];
const tint = (change: number) =>
  `color-mix(in oklab, var(--color-${change >= 0 ? "pos" : "neg"}) ${Math.round(8 + 57 * Math.min(Math.abs(change) / FULL, 1))}%, var(--color-panel-2))`;

type Select = (ref: MarketRef) => void;
const HEADING_PX = 15;

/** Perps as tiles: size = volume, colour = 24h change. `onSelect` is absent without a link group. */
export function Heatmap({ rows, grouped, onGroup, onSelect }: { rows: Row[]; grouped: boolean; onGroup: (on: boolean) => void; onSelect?: Select }) {
  const [ref, box] = useBox<HTMLDivElement>();
  const isEmpty = !rows.some((r) => r.ticker?.volume24h);

  return (
    <div className="flex h-full flex-col gap-2 p-2">
      <div ref={ref} className="relative min-h-0 flex-1 overflow-hidden">
        {isEmpty ? <WidgetEmpty message="No volume data yet." /> : grouped ? <Sectors rows={rows} {...box} onSelect={onSelect} /> : <Tiles rows={rows} {...box} onSelect={onSelect} />}
      </div>
      <div className="flex shrink-0 items-center gap-1 text-[10px] tabular-nums">
        {LEGEND.map((c) => (
          <span key={c} className="w-9 rounded-[3px] text-center" style={{ background: tint(c) }} aria-hidden>
            {formatPct(c, 0)}
          </span>
        ))}
        <span className="ml-auto truncate text-muted-foreground">Bigger = more volume</span>
        <Label className="ml-2 gap-1.5 text-[11px] whitespace-nowrap">
          By sector
          <Switch checked={grouped} onCheckedChange={onGroup} />
        </Label>
      </div>
    </div>
  );
}

type BoxProps = { rows: Row[]; w: number; h: number; onSelect?: Select };

function Sectors({ rows, w, h, onSelect }: BoxProps) {
  // a sector is as big as its tiles together
  const size = (s: { rows: Row[] }) => s.rows.reduce((n, r) => n + tileSize(r.ticker?.volume24h), 0);
  return treemap(bySector(rows), size, w, h).map(({ row: s, ...at }) => (
    <section key={s.name} className="absolute p-0.5" style={{ left: at.x, top: at.y, width: at.w, height: at.h }}>
      <h4 className="truncate text-[10px]" style={{ height: HEADING_PX }} title={`${s.name} ${formatPct(s.change)}, ${formatCompactUsd(s.volume)} volume`}>
        {s.name} <span className={s.change >= 0 ? "text-pos" : "text-neg"}>{formatPct(s.change, 1)}</span>
      </h4>
      <div className="relative">
        <Tiles rows={s.rows} w={at.w - 4} h={at.h - 4 - HEADING_PX} onSelect={onSelect} />
      </div>
    </section>
  ));
}

function Tiles({ rows, w: width, h: height, onSelect }: BoxProps) {
  return treemap(rows, (r) => tileSize(r.ticker?.volume24h), width, height).map(({ row: { market: m, ticker }, x, y, w, h }) => {
          const change = ticker?.change24h ?? 0;
          const min = Math.min(w, h);
          const label = `${m.name} on ${VENUE_LABEL[m.venue]}: ${formatPct(change)}, ${formatCompactUsd(ticker?.volume24h ?? 0)} volume`;
          return (
            <div key={m.id} className="absolute p-px" style={{ left: x, top: y, width: w, height: h }}>
              <button
                type="button"
                aria-label={label}
                title={label}
                aria-disabled={!onSelect}
                onClick={() => onSelect?.(m)}
                className="flex h-full w-full flex-col items-center justify-center gap-0.5 overflow-hidden rounded-[4px] leading-tight whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset aria-disabled:cursor-default"
                style={{ background: tint(change), fontSize: min > 90 ? 15 : min > 55 ? 11 : 10 }}
              >
                <CoinIcon symbol={m.symbol} size={min > 90 ? 32 : min > 55 ? 20 : 14} />
                {min > 34 && (
                  <span className="flex items-center gap-1">
                    {m.symbol} {min > 55 && <VenueLogo venue={m.venue} size={11} />}
                  </span>
                )}
                {min > 46 && <span className="tabular-nums">{formatPct(change)}</span>}
              </button>
            </div>
          );
        });
}
