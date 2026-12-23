import { useMemo } from "react";
import { source } from "@/data/source";
import { usePoll } from "@/lib/usePoll";
import type { Market } from "@/model";
import { H, W, corners, moveHexes } from "./hexbin";

const DAYS = 90;
const HOUR_MS = 3_600_000;

/** Which hourly moves and volumes are normal for this market, and where the last hour sits. */
export function MoveHex({ market }: { market: Market }) {
  const { data, error } = usePoll(() => {
    const now = Math.floor(Date.now() / 1000);
    return source.candles(market.venue, market.symbol, "1h", now - DAYS * 86_400, now);
  }, HOUR_MS, [market.id]);
  const hexes = useMemo(() => data && moveHexes(data, Date.now() / 1000), [data]);

  if (!hexes) {
    const message = error ? "Price history unavailable." : data ? "No price history yet." : "Loading price history…";
    return <p className="py-4 text-center text-[11px] text-muted-foreground">{message}</p>;
  }
  const { cells, max, latest } = hexes;
  const ring = cells.find((c) => c.key === latest);
  return (
    <figure className="flex shrink-0 flex-col gap-1 text-[11px] text-muted-foreground">
      <figcaption className="flex justify-between gap-2">
        <span>Hourly moves, up to {DAYS} days. Brighter = more common</span>
        <span className="shrink-0">Ring = last hour</span>
      </figcaption>
      <svg viewBox={`0 0 ${W} ${H}`} className="block w-full" role="img" aria-label="Hourly price move against volume">
        {cells.map((c) => (
          <polygon
            key={c.key}
            points={corners(c.x, c.y)}
            fill={c.count ? `color-mix(in oklab, var(--color-warn) ${Math.round(12 + 88 * Math.sqrt(c.count / max))}%, var(--color-panel-2))` : "var(--color-panel-2)"}
            fillOpacity={c.count ? 1 : 0.45}
          >
            {c.count > 0 && <title>{`${c.count} hour${c.count === 1 ? "" : "s"}`}</title>}
          </polygon>
        ))}
        {ring && <polygon points={corners(ring.x, ring.y)} fill="none" stroke="var(--color-foreground)" strokeWidth={2} />}
      </svg>
      <div className="flex justify-between gap-2">
        <span>−2% or worse</span>
        <span>Higher = more volume</span>
        <span>+2% or better</span>
      </div>
    </figure>
  );
}
