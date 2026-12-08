import type { Vela } from "@luxalgo/vela";
import { Button } from "@/components/ui/button";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import type { ScalePrefs } from "../chartConfig";
import { RANGE_PRESETS, type RangePreset } from "./ranges";

type Props = {
  chart: Vela | null;
  scale: ScalePrefs;
  onScale: (scale: ScalePrefs) => void;
  onRange: (preset: RangePreset) => void;
};

const CHIP = "h-5 min-w-0 rounded-md px-1.5 text-[11px] font-normal";
const clockFormat = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hour12: false,
  timeZoneName: "shortOffset",
});

export function BottomBar({ chart, scale, onScale, onRange }: Props) {
  return (
    <div className="flex h-7 shrink-0 items-center gap-0.5 overflow-x-auto border-t border-line px-2 [scrollbar-width:none]">
      {RANGE_PRESETS.map((p) => (
        <Button key={p.label} variant="ghost" size="xs" className={CHIP} onClick={() => onRange(p)}>
          {p.label}
        </Button>
      ))}
      <span className="ml-auto" />
      <Clock />
      <span aria-hidden className="mx-1 h-3.5 w-px bg-line" />
      <ScaleToggle label="%" title="Percent scale" on={scale.percent} onClick={() => onScale({ ...scale, percent: !scale.percent })} />
      <ScaleToggle label="log" title="Logarithmic scale" on={scale.log} onClick={() => onScale({ ...scale, log: !scale.log })} />
      <AutoScaleToggle chart={chart} />
    </div>
  );
}

/** Ticks every second on its own so the bar doesn't re-render. */
function Clock() {
  const now = useNow();
  return <span className="shrink-0 px-1 font-mono text-[11px] text-muted-foreground tabular-nums">{clockFormat.format(now)}</span>;
}

function ScaleToggle({ label, title, on, onClick }: { label: string; title: string; on: boolean; onClick: () => void }) {
  return (
    <Button variant="ghost" size="xs" aria-pressed={on} aria-label={title} title={title} onClick={onClick} className={cn(CHIP, on ? "text-up" : "text-muted-foreground")}>
      {label}
    </Button>
  );
}

/** Dragging the price axis turns autoscale off inside Vela; `auto` turns it back on. */
function AutoScaleToggle({ chart }: { chart: Vela | null }) {
  // ponytail: polls Vela's autoScale each second (no change event); subscribe if Vela adds one.
  useNow();
  const on = chart?.renderer.get("autoScale") !== false;
  return <ScaleToggle label="auto" title="Auto-fit price scale" on={on} onClick={() => chart?.renderer.set("autoScale", !on)} />;
}
