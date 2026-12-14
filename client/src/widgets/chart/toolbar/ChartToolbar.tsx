import {
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconChartCandle,
  IconChartLine,
  IconChevronDown,
  IconLayoutSidebarRight,
} from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import { INDICATORS, QUICK_TIMEFRAMES, type ChartConfig, type ChartType, type ConfigPatch } from "../chartConfig";
import type { Fullscreen } from "./useFullscreen";

export type ChartTab = "chart" | "funding";

type Props = {
  config: ChartConfig;
  update: (patch: ConfigPatch) => void;
  tab: ChartTab;
  onTab: (tab: ChartTab) => void;
  isPerp: boolean;
  timeframes: Timeframe[];
  fullscreen: Fullscreen;
};
type Timeframe = { value: string; label: string };

const CHIP = "h-6 min-w-0 rounded-chip px-2 text-[11px]";

export function ChartToolbar({ config, update, tab, onTab, isPerp, timeframes, fullscreen }: Props) {
  const bookOn = config.bookPanel ?? false;
  return (
    <div className="flex h-9 shrink-0 items-center gap-1 overflow-x-auto px-2 [scrollbar-width:none]">
      {isPerp && (
        <Tabs value={tab} onValueChange={(v) => onTab(v as ChartTab)} className="mr-1">
          <TabsList className="h-7">
            <TabsTrigger value="chart" className="text-[12px]">
              Chart
            </TabsTrigger>
            <TabsTrigger value="funding" className="text-[12px]">
              Funding
            </TabsTrigger>
          </TabsList>
        </Tabs>
      )}
      {tab === "chart" && <ChartControls config={config} update={update} isPerp={isPerp} timeframes={timeframes} />}
      <div className="ml-auto flex items-center gap-0.5">
        {isPerp && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-pressed={bookOn}
            aria-label={bookOn ? "Hide order book" : "Show order book"}
            title="Order book"
            className={cn(bookOn && "text-up")}
            onClick={() => update({ bookPanel: !bookOn })}
          >
            <IconLayoutSidebarRight aria-hidden />
          </Button>
        )}
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={fullscreen.isFullscreen ? "Exit fullscreen" : "Fullscreen"}
          title={fullscreen.isFullscreen ? "Exit fullscreen (Esc)" : "Fullscreen"}
          onClick={fullscreen.toggle}
        >
          {fullscreen.isFullscreen ? <IconArrowsMinimize aria-hidden /> : <IconArrowsMaximize aria-hidden />}
        </Button>
      </div>
    </div>
  );
}

type ControlProps = Pick<Props, "config" | "update" | "isPerp" | "timeframes">;

function ChartControls({ config, update, isPerp, timeframes }: ControlProps) {
  return (
    <>
      <IntervalPicker value={config.timeframe} options={timeframes} onChange={(timeframe) => update({ timeframe })} />
      {isPerp && (
        <ToggleGroup
          type="single"
          size="sm"
          spacing={0}
          value={config.chartType}
          onValueChange={(v) => v && update({ chartType: v as ChartType })}
          aria-label="Chart type"
        >
          <ToggleGroupItem value="candles" aria-label="Candles" className={CHIP}>
            <IconChartCandle aria-hidden />
          </ToggleGroupItem>
          <ToggleGroupItem value="line" aria-label="Line" className={CHIP}>
            <IconChartLine aria-hidden />
          </ToggleGroupItem>
        </ToggleGroup>
      )}
      <IndicatorsMenu selected={config.indicators} onChange={(indicators) => update({ indicators })} />
    </>
  );
}

function IntervalPicker({ value, options, onChange }: { value: string; options: Timeframe[]; onChange: (timeframe: string) => void }) {
  const quick = options.filter((t) => QUICK_TIMEFRAMES.includes(t.value));
  const other = options.find((t) => t.value === value && !QUICK_TIMEFRAMES.includes(t.value));
  return (
    <>
      <ToggleGroup type="single" size="sm" spacing={0} value={value} onValueChange={(v) => v && onChange(v)} aria-label="Timeframe">
        {quick.map((t) => (
          <ToggleGroupItem key={t.value} value={t.value} className={CHIP}>
            {t.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="xs" aria-label="All timeframes" className={cn(CHIP, other ? "bg-panel-2" : "text-muted-foreground")}>
            {other?.label ?? "More"}
            <IconChevronDown aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start">
          <DropdownMenuRadioGroup value={value} onValueChange={onChange}>
            {options.map((t) => (
              <DropdownMenuRadioItem key={t.value} value={t.value}>
                {t.label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );
}

function IndicatorsMenu({ selected, onChange }: { selected: string[]; onChange: (ids: string[]) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="xs" className="rounded-chip text-[11px]">
          Indicators{selected.length > 0 && ` · ${selected.length}`}
          <IconChevronDown aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        {INDICATORS.map((i) => (
          <DropdownMenuCheckboxItem
            key={i.id}
            checked={selected.includes(i.id)}
            onSelect={(e) => e.preventDefault()}
            onCheckedChange={(on) => onChange(on ? [...selected, i.id] : selected.filter((x) => x !== i.id))}
          >
            {i.label}
          </DropdownMenuCheckboxItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
