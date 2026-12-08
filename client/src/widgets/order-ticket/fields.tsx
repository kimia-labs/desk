import type { KeyboardEvent, ReactNode } from "react";
import { Checkbox } from "@/components/ui/checkbox";
import { NumericInput } from "@/components/ui/numeric-input";
import { Label } from "@/components/ui/label";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { stepDecimals } from "@/lib/trading";
import { INPUT_CLASS } from "./TpslSection";

const SHIFT_STEP_MULTIPLIER = 10;
/** Input chrome comes from the AmountField wrapper; strip the shadcn box. */
const BARE_INPUT_CLASS =
  "h-auto min-w-0 flex-1 rounded-none border-0 bg-transparent p-0 font-mono text-[18px] shadow-none outline-none placeholder:text-faint focus-visible:ring-0 aria-invalid:ring-0 md:text-[18px] dark:bg-transparent";
const ARROW_DIRECTION: Record<string, 1 | -1 | undefined> = { ArrowUp: 1, ArrowDown: -1 };

export function Segmented({
  label,
  value,
  onChange,
  items,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  items: { value: string; label: string }[];
}) {
  return (
    <ToggleGroup
      type="single"
      aria-label={label}
      value={value}
      onValueChange={(v) => v && onChange(v)}
      spacing={0}
      className="w-full rounded-control bg-background/40 p-0.5"
    >
      {items.map((item) => (
        <ToggleGroupItem
          key={item.value}
          value={item.value}
          size="sm"
          className="flex-1 rounded-[8px]! text-[12px] text-muted-foreground data-[state=on]:bg-panel-2 data-[state=on]:text-foreground"
        >
          {item.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}

/** Label row + large numeric input with suffix + optional quick-fill chips. */
export function AmountField({
  id,
  label,
  aside,
  value,
  placeholder,
  onChange,
  step,
  suffix,
  chips,
  decimals,
}: {
  id: string;
  label: string;
  aside?: string;
  value: string;
  placeholder: string;
  onChange: (v: string) => void;
  /** ↑/↓ increment (tick or lot) */
  step: number;
  /** digits allowed after the point (tick / lot decimals) */
  decimals?: number;
  suffix: ReactNode;
  chips?: { label: string; onClick: () => void }[];
}) {
  function onArrow(e: KeyboardEvent<HTMLInputElement>) {
    const direction = ARROW_DIRECTION[e.key];
    if (!direction) return;
    e.preventDefault();
    const delta = direction * step * (e.shiftKey ? SHIFT_STEP_MULTIPLIER : 1);
    const snapped = Math.round((Number(value) || 0) / step) * step;
    onChange(Math.max(0, snapped + delta).toFixed(stepDecimals(step, 0)));
  }

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between">
        <Label htmlFor={id} className="text-[12px] font-normal text-muted-foreground">
          {label}
        </Label>
        {aside && <span className="font-mono text-[11px] text-muted-foreground">{aside}</span>}
      </div>
      <div className="flex h-12 items-center gap-2 rounded-control bg-background/40 px-3 ring-ring/50 focus-within:ring-2">
        <NumericInput
          id={id}
          decimals={decimals}
          placeholder={placeholder}
          value={value}
          onChange={onChange}
          onKeyDown={onArrow}
          className={BARE_INPUT_CLASS}
        />
        {suffix}
      </div>
      {chips ? (
        <div className="grid grid-cols-4 gap-1">
          {chips.map((c) => (
            <button
              key={c.label}
              type="button"
              tabIndex={-1}
              onClick={c.onClick}
              className="h-7 truncate rounded-md bg-background/40 px-1 font-mono text-[11px] text-muted-foreground transition-colors hover:bg-panel-2 hover:text-foreground"
            >
              {c.label}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

export function CheckField({ id, label, checked, onChange }: { id: string; label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <div className="flex items-center gap-2">
      <Checkbox id={id} checked={checked} onCheckedChange={(v) => onChange(v === true)} />
      <Label htmlFor={id} className="text-[12px] font-normal">
        {label}
      </Label>
    </div>
  );
}

/** Compact labelled input for the advanced order inputs (lots, minutes, %, skew). */
export function NumberField({
  id,
  label,
  value,
  onChange,
  placeholder,
  suffix,
  decimals,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  suffix?: string;
  /** digits allowed after the point; 0 = whole numbers (counts) */
  decimals?: number;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <Label htmlFor={id} className="text-[11px] font-normal text-muted-foreground">
        {label}
      </Label>
      <div className="relative">
        <NumericInput id={id} decimals={decimals} placeholder={placeholder} value={value} onChange={onChange} className={INPUT_CLASS} />
        {suffix ? <span className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-[11px] text-muted-foreground">{suffix}</span> : null}
      </div>
    </div>
  );
}
