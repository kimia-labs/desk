import { useState } from "react";
import { IconPlayerPlayFilled, IconPlayerStopFilled, IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NumericInput } from "@/components/ui/numeric-input";
import { Switch } from "@/components/ui/switch";
import { Label } from "@/components/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList } from "@/components/ui/command";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { VenueLogo } from "@/components/market";
import { VENUE_LABEL } from "@/model";
import { marketById, useMarket } from "@/store/market";
import { cn } from "@/lib/utils";
import { INTERVALS, RANGE_PRESETS, marketShort, pickable, type BtInterval, type RangePreset } from "../math";
import { MarketLogo } from "../MarketLogo";
import { Pills } from "../Pills";
import { cancel, run, setForm, useBacktest } from "../useBacktest";
import { CohortRow } from "./CohortRow";

const MAX_MARKETS = 8;
const MODES = [
  { value: "markets" as const, label: "Markets" },
  { value: "cohort" as const, label: "Cohort" },
];
const RANGES = [...RANGE_PRESETS.map((r) => ({ value: r, label: r })), { value: "custom" as const, label: "Custom" }];
const pct = (f: number) => `${+(f * 100).toPrecision(3)}%`;
const today = () => new Date().toISOString().slice(0, 10);

/** Run form: markets (first traded) or a recorded cohort, interval, range, capital, slippage; Run / Cancel. */
export function RunBar() {
  const form = useBacktest((s) => s.form);
  const live = useBacktest((s) => s.live);
  const runOnSave = useBacktest((s) => s.runOnSave);
  const mode = useBacktest((s) => s.mode);
  const traded = form.markets[0] ? marketById(form.markets[0]) : undefined;

  return (
    <section aria-label="Run settings" className="flex shrink-0 flex-col gap-2.5 border-t border-line p-3">
      <Pills label="Run on" size="sm" value={mode} options={MODES} onChange={(m) => useBacktest.setState({ mode: m })} className="self-start" />
      {mode === "cohort" ? (
        <CohortRow />
      ) : (
        <>
          <div className="flex min-w-0 flex-wrap items-center gap-1.5">
            <span className="w-16 shrink-0 text-[11px] text-faint">Markets</span>
            {form.markets.map((id, i) => (
              <MarketChip key={id} id={id} traded={i === 0} />
            ))}
            {form.markets.length < MAX_MARKETS && <AddMarket />}
          </div>
          <p className="-mt-1 pl-[70px] text-[11px] text-faint">
            {traded?.costs
              ? `Fees ${pct(traded.costs.takerFee)} taker · ${pct(traded.costs.makerFee)} maker · maint. margin ${pct(traded.costs.maintMargin)}`
              : form.markets.length
                ? "Fees: from the venue at run time"
                : "First market is traded; others are readable with request.security"}
          </p>
        </>
      )}

      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <Select value={form.interval} onValueChange={(v) => setForm({ interval: v as BtInterval })}>
          <SelectTrigger size="sm" aria-label="Interval" className="w-20">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {INTERVALS.map((i) => (
              <SelectItem key={i} value={i}>
                {i}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {mode === "markets" && <Pills label="Range" size="sm" value={form.range} options={RANGES} onChange={(range: RangePreset) => setForm({ range })} />}
        {mode === "markets" && form.range === "custom" && (
          <div className="flex items-center gap-1 text-[11px] text-faint">
            <Input type="date" aria-label="From (UTC)" max={form.to || today()} value={form.from} onChange={(e) => setForm({ from: e.target.value })} className="h-7 w-32 text-[12px]" />
            –
            <Input type="date" aria-label="To (UTC)" min={form.from} max={today()} value={form.to} onChange={(e) => setForm({ to: e.target.value })} className="h-7 w-32 text-[12px]" />
          </div>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <label className="flex items-center gap-1.5 text-[11px] text-faint">
          Capital $
          <div className="w-24">
            <NumericInput value={form.capital} onChange={(capital) => setForm({ capital })} decimals={2} min={1} className="h-7 text-[12px]" />
          </div>
        </label>
        <label className="flex items-center gap-1.5 text-[11px] text-faint">
          Slippage
          <div className="w-14">
            <NumericInput value={form.slippageBps} onChange={(slippageBps) => setForm({ slippageBps })} decimals={1} min={0} max={500} className="h-7 text-[12px]" />
          </div>
          bps
        </label>
        <div className="ml-auto flex items-center gap-3">
          <div className="flex items-center gap-1.5">
            <Switch id="run-on-save" checked={runOnSave} onCheckedChange={(v) => useBacktest.setState({ runOnSave: v })} />
            <Label htmlFor="run-on-save" className="text-[11px] font-normal text-faint">
              Run on save
            </Label>
          </div>
          {live ? (
            <Button variant="secondary" onClick={() => void cancel()} disabled={!live.id}>
              <IconPlayerStopFilled aria-hidden /> Cancel
            </Button>
          ) : (
            <Tooltip>
              <TooltipTrigger asChild>
                <Button onClick={() => void run()}>
                  <IconPlayerPlayFilled aria-hidden /> Run
                </Button>
              </TooltipTrigger>
              <TooltipContent>{mode === "cohort" ? "Run on every recorded launch (⌘↵)" : "Run backtest (⌘↵)"}</TooltipContent>
            </Tooltip>
          )}
        </div>
      </div>
    </section>
  );
}

function MarketChip({ id, traded }: { id: string; traded: boolean }) {
  const remove = () => setForm({ markets: useBacktest.getState().form.markets.filter((m) => m !== id) });
  const makeTraded = () => setForm({ markets: [id, ...useBacktest.getState().form.markets.filter((m) => m !== id)] });
  const venue = marketById(id)?.venue;
  return (
    <span className={cn("inline-flex h-7 items-center rounded-full pl-1.5 text-[12px] ring-1", traded ? "bg-panel-2 ring-primary/50" : "ring-line")}>
      <span className="mr-1.5 flex">
        <MarketLogo id={id} size={16} />
      </span>
      {traded ? (
        <span className="flex items-center gap-1.5">
          {marketShort(id)}
          <span className="text-[10px] text-primary">traded</span>
        </span>
      ) : (
        <Tooltip>
          <TooltipTrigger asChild>
            <button type="button" onClick={makeTraded} className="rounded-full outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
              {marketShort(id)}
            </button>
          </TooltipTrigger>
          <TooltipContent>Make this the traded market</TooltipContent>
        </Tooltip>
      )}
      {venue && (
        <span className="ml-1.5 flex items-center gap-1 text-[10px] text-faint">
          <VenueLogo venue={venue} size={12} /> {VENUE_LABEL[venue]}
        </span>
      )}
      <button type="button" onClick={remove} aria-label={`Remove ${marketShort(id)}`} className="ml-0.5 grid size-7 place-items-center rounded-full text-faint outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
        <IconX className="size-3" aria-hidden />
      </button>
    </span>
  );
}

function AddMarket() {
  const [open, setOpen] = useState(false);
  const markets = useMarket((s) => s.markets);
  const chosen = useBacktest((s) => s.form.markets);
  const options = pickable(markets, chosen);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button size="sm" variant="ghost" className="rounded-full text-faint" aria-label="Add market">
          <IconPlus aria-hidden /> {chosen.length ? "Add" : "Add market"}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-64 p-0">
        <Command>
          <CommandInput placeholder="Search markets" />
          <CommandList>
            <CommandEmpty>{markets.length ? "No match" : "No markets loaded"}</CommandEmpty>
            {options.map((m) => (
              <CommandItem
                key={m.id}
                value={`${m.symbol} ${m.name} ${VENUE_LABEL[m.venue]}`}
                onSelect={() => {
                  setForm({ markets: [...chosen, m.id] });
                  setOpen(false);
                }}
              >
                <MarketLogo id={m.id} size={16} />
                <span className="flex-1 truncate">{m.name}</span>
                <VenueLogo venue={m.venue} size={12} />
                <span className="text-[11px] text-faint">{VENUE_LABEL[m.venue]}</span>
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
