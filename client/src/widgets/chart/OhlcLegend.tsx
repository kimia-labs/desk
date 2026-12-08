import { useEffect, useState } from "react";
import type { DataWindowReadout, Vela } from "@luxalgo/vela";
import { useNow } from "@/lib/useNow";

/** O H L C of the hovered bar (latest bar off the plot), from Vela's data-window readout. */
export function OhlcLegend({ chart, left }: { chart: Vela | null; left: number }) {
  const readout = useReadout(chart);
  const ohlc = readout?.ohlc;
  if (!ohlc) return null;
  const tone = ohlc.up ? "text-pos" : "text-neg";
  const parts: [string, string][] = [["O", ohlc.o], ["H", ohlc.h], ["L", ohlc.l], ["C", ohlc.c]];
  return (
    <div style={{ left }} className="pointer-events-none absolute top-1.5 z-10 flex gap-2 font-mono text-[11px] tabular-nums">
      {parts.map(([k, v]) => (
        <span key={k}>
          <span className="text-muted-foreground">{k}</span> <span className={tone}>{v}</span>
        </span>
      ))}
      {ohlc.vol && (
        <span>
          <span className="text-muted-foreground">Vol</span> <span className={tone}>{ohlc.vol}</span>
        </span>
      )}
    </div>
  );
}

/** Refreshes on crosshair moves and each second (live bar ticks with the cursor away). */
function useReadout(chart: Vela | null) {
  const [readout, setReadout] = useState<DataWindowReadout | null>(null);
  const now = useNow();
  useEffect(() => {
    if (!chart) return;
    return chart.renderer.onCrosshairMove(() => setReadout(chart.renderer.dataWindowReadout()));
  }, [chart]);
  useEffect(() => {
    if (chart) setReadout(chart.renderer.dataWindowReadout());
  }, [chart, now]);
  return readout;
}
