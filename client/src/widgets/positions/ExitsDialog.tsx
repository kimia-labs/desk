import { useState, type FormEvent } from "react";
import { IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { NumericInput } from "@/components/ui/numeric-input";
import { formatNumber } from "@/lib/format";
import { TRAIL_MAX_PCT, TRAIL_MIN_PCT, placeTargets, startTrail, targetsError, type Target } from "@/lib/exits";
import { stepDecimals } from "@/lib/trading";
import type { Position } from "@/model";
import { marketById } from "@/store/market";

const INPUT_CLASS = "h-8 tabular-nums text-[12px]";
const START: Target[] = [
  { price: "", pct: "50" },
  { price: "", pct: "30" },
  { price: "", pct: "20" },
];
const MAX_TARGETS = 6;
const TRAIL_PRESETS = ["1", "2", "5"];

/** Several take-profits at once, and a stop that follows the price. */
export function ExitsDialog({ position, open, onOpenChange }: { position: Position; open: boolean; onOpenChange: (open: boolean) => void }) {
  const market = marketById(`${position.venue}:${position.symbol}`);
  const decimals = stepDecimals(market?.tick, market?.decimals ?? 2);
  const close = () => onOpenChange(false);
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="gap-5 text-[12px] sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>
            Exits for {market?.name ?? position.symbol} {position.side}
          </DialogTitle>
          <DialogDescription>
            Entry {formatNumber(position.entry, decimals)} · Mark {formatNumber(position.mark, decimals)} · Size {position.size}
          </DialogDescription>
        </DialogHeader>
        <TargetsForm position={position} decimals={decimals} onDone={close} />
        <TrailForm position={position} decimals={decimals} onDone={close} />
      </DialogContent>
    </Dialog>
  );
}

type FormProps = { position: Position; decimals: number; onDone: () => void };

function TargetsForm({ position, decimals, onDone }: FormProps) {
  const [targets, setTargets] = useState(START);
  const [isSending, setSending] = useState(false);
  const used = targets.filter((t) => t.price !== "");
  const error = used.length > 0 ? targetsError(position, used) : null;
  const edit = (i: number, patch: Partial<Target>) => setTargets(targets.map((t, j) => (j === i ? { ...t, ...patch } : t)));
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (error || used.length === 0) return;
    setSending(true);
    const isPlaced = await placeTargets(position, used);
    setSending(false);
    if (isPlaced) onDone();
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-2">
      <h4 className="font-medium">Take-profit targets</h4>
      {targets.map((t, i) => (
        <div key={i} className="flex items-center gap-1.5">
          <span className="w-8 shrink-0 text-muted-foreground">TP{i + 1}</span>
          <NumericInput aria-label={`TP${i + 1} price`} placeholder="Price" decimals={decimals} value={t.price} onChange={(price) => edit(i, { price })} className={INPUT_CLASS} />
          <NumericInput aria-label={`TP${i + 1} % of position`} decimals={0} value={t.pct} onChange={(pct) => edit(i, { pct })} className={`${INPUT_CLASS} w-16 shrink-0`} />
          <span className="text-muted-foreground">%</span>
          <Button type="button" size="icon-xs" variant="ghost" aria-label={`Remove TP${i + 1}`} disabled={targets.length === 1} onClick={() => setTargets(targets.filter((_, j) => j !== i))}>
            <IconX aria-hidden />
          </Button>
        </div>
      ))}
      {error && (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      )}
      <p className="text-[11px] text-muted-foreground">Placed on the venue as reduce-only limit orders, so they work with Desk closed. Cancel leftovers in Open orders.</p>
      <div className="flex justify-between">
        <Button type="button" size="sm" variant="ghost" disabled={targets.length >= MAX_TARGETS} onClick={() => setTargets([...targets, { price: "", pct: "" }])}>
          <IconPlus aria-hidden />
          Target
        </Button>
        <Button type="submit" size="sm" disabled={isSending || used.length === 0 || error !== null}>
          {isSending ? "Placing…" : "Place targets"}
        </Button>
      </div>
    </form>
  );
}

function TrailForm({ position, decimals, onDone }: FormProps) {
  const [pct, setPct] = useState("2");
  const [isStarting, setStarting] = useState(false);
  const distance = Number(pct);
  const isValid = distance >= TRAIL_MIN_PCT && distance <= TRAIL_MAX_PCT;
  const firstStop = position.mark * (1 + ((position.side === "long" ? -1 : 1) * distance) / 100);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!isValid) return;
    setStarting(true);
    const isStarted = await startTrail(position, distance);
    setStarting(false);
    if (isStarted) onDone();
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-2 border-t border-line pt-4">
      <h4 className="font-medium">Trailing stop</h4>
      <div className="flex items-center gap-1.5">
        <NumericInput aria-label="Trailing distance in %" decimals={2} value={pct} onChange={setPct} aria-invalid={!isValid} className={`${INPUT_CLASS} w-20 shrink-0`} />
        <span className="text-muted-foreground">%</span>
        {TRAIL_PRESETS.map((p) => (
          <Button key={p} type="button" size="xs" variant="secondary" onClick={() => setPct(p)}>
            {p}%
          </Button>
        ))}
        <span className="ml-auto tabular-nums text-muted-foreground">{isValid ? `Stop ≈ ${formatNumber(firstStop, decimals)}` : `${TRAIL_MIN_PCT} to ${TRAIL_MAX_PCT}%`}</span>
      </div>
      <p className="text-[11px] text-muted-foreground">
        Puts a stop-loss on the venue first, then moves it as price goes your way, never back. It only moves while Desk is open and unlocked; otherwise the last stop stays on the venue. If you cancel that stop, it is placed again: cancel the trail in Algos instead. A tighter stop you already have is kept.
      </p>
      <Button type="submit" size="sm" disabled={isStarting || !isValid} className="self-end">
        {isStarting ? "Starting…" : "Start trailing"}
      </Button>
    </form>
  );
}
