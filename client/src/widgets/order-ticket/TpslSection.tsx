import { IconChevronDown } from "@tabler/icons-react";
import { NumericInput } from "@/components/ui/numeric-input";
import { Label } from "@/components/ui/label";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { formatNumber } from "@/lib/format";
import { tpslTrigger, type PerpSide, type TpslErrors, type TpslKind, type TpslLeg } from "@/lib/trading";
import { cn } from "@/lib/utils";

type TriggerMode = "price" | "pct";
export type LegDraft = { mode: TriggerMode; trigger: string; limit: string };
export type TpslDraft = { open: boolean; tp: LegDraft; sl: LegDraft };

const EMPTY_LEG: LegDraft = { mode: "price", trigger: "", limit: "" };
export const EMPTY_TPSL: TpslDraft = { open: false, tp: EMPTY_LEG, sl: EMPTY_LEG };

/** Keeps the section open for the next order; only the typed legs reset. */
export const clearTpslLegs = (draft: TpslDraft): TpslDraft => ({ ...EMPTY_TPSL, open: draft.open });

/** Typed leg → prices (% mode resolves against entry); undefined while it is empty. A limit without a trigger is no exit: it gets trigger 0, which validateTpsl refuses. */
function resolveLeg(leg: LegDraft, entry: number, side: PerpSide, kind: TpslKind): TpslLeg | undefined {
  if (leg.trigger.trim() === "") return leg.limit.trim() === "" ? undefined : { trigger: 0, limit: Number(leg.limit) };
  const typed = Number(leg.trigger);
  const trigger = leg.mode === "pct" ? tpslTrigger(entry, typed, side, kind) : typed;
  return leg.limit.trim() === "" ? { trigger } : { trigger, limit: Number(leg.limit) };
}

export type TpslLegs = { takeProfit?: TpslLeg; stopLoss?: TpslLeg };

/** What a collapsed section still sends, e.g. "TP 210 · SL 5%"; "" when nothing is typed. */
export function typedLegs({ tp, sl }: TpslDraft): string {
  const text = (label: string, leg: LegDraft) => {
    if (leg.trigger.trim() === "") return leg.limit.trim() === "" ? null : `${label}: no trigger`;
    return `${label} ${leg.trigger}${leg.mode === "pct" ? "%" : ""}`;
  };
  return [text("TP", tp), text("SL", sl)].filter(Boolean).join(" · ");
}

/** Both typed legs, resolved against entry. A collapsed section still counts: hiding a stop must not drop it. */
export function resolveLegs(draft: TpslDraft, entry: number, side: PerpSide): TpslLegs {
  return { takeProfit: resolveLeg(draft.tp, entry, side, "tp"), stopLoss: resolveLeg(draft.sl, entry, side, "sl") };
}

const describeLeg = (leg: TpslLeg, decimals: number) =>
  `${formatNumber(leg.trigger, decimals)} → ${leg.limit === undefined ? "market" : `limit ${formatNumber(leg.limit, decimals)}`}`;

/** Review popup rows for the set legs. */
export function tpslReviewRows(legs: TpslLegs, decimals: number): [string, string][] {
  const rows: [string, string][] = [];
  if (legs.takeProfit) rows.push([LEG_LABEL.tp, describeLeg(legs.takeProfit, decimals)]);
  if (legs.stopLoss) rows.push([LEG_LABEL.sl, describeLeg(legs.stopLoss, decimals)]);
  return rows;
}

const LEG_LABEL: Record<TpslKind, string> = { tp: "Take profit", sl: "Stop loss" };
const ERROR_KEY: Record<TpslKind, keyof TpslErrors> = { tp: "takeProfit", sl: "stopLoss" };
export const PCT_DECIMALS = 2;
export const INPUT_CLASS ="h-9 rounded-control border-0 bg-background/40 tabular-nums text-[13px] dark:bg-background/40";
const TRIGGER_MODES: { value: TriggerMode; label: string }[] = [
  { value: "price", label: "Price" },
  { value: "pct", label: "%" },
];
const MODE_ITEM_CLASS = "h-5 rounded-[5px]! px-2 text-[11px] text-muted-foreground data-[state=on]:bg-panel-2 data-[state=on]:text-foreground";

/** Collapsible TP / SL legs (perps, not reduce-only). */
export function TpslSection({
  id,
  draft,
  onChange,
  entry,
  side,
  decimals,
  errors,
}: {
  id: string;
  draft: TpslDraft;
  onChange: (draft: TpslDraft) => void;
  entry: number;
  side: PerpSide;
  decimals: number;
  errors: TpslErrors;
}) {
  const bodyId = `${id}-tpsl`;
  return (
    <section className="flex flex-col gap-3">
      <button
        type="button"
        aria-expanded={draft.open}
        aria-controls={bodyId}
        onClick={() => onChange({ ...draft, open: !draft.open })}
        className="flex items-center justify-between text-muted-foreground hover:text-foreground"
      >
        <span className="shrink-0">TP / SL</span>
        {!draft.open && <span className="ml-auto truncate pl-3 pr-1.5 tabular-nums text-foreground">{typedLegs(draft)}</span>}
        <IconChevronDown className={cn("h-3.5 w-3.5 shrink-0 transition-transform", draft.open && "rotate-180")} aria-hidden />
      </button>
      {draft.open ? (
        <div id={bodyId} className="flex flex-col gap-3">
          {(["tp", "sl"] as const).map((kind) => (
            <LegField
              key={kind}
              id={`${bodyId}-${kind}`}
              kind={kind}
              leg={draft[kind]}
              onChange={(leg) => onChange({ ...draft, [kind]: leg })}
              resolved={resolveLeg(draft[kind], entry, side, kind)}
              decimals={decimals}
              error={errors[ERROR_KEY[kind]]}
            />
          ))}
        </div>
      ) : null}
    </section>
  );
}

function LegField({
  id,
  kind,
  leg,
  onChange,
  resolved,
  decimals,
  error,
}: {
  id: string;
  kind: TpslKind;
  leg: LegDraft;
  onChange: (leg: LegDraft) => void;
  resolved: TpslLeg | undefined;
  decimals: number;
  error?: string;
}) {
  const label = LEG_LABEL[kind];
  const showResolved = leg.mode === "pct" && resolved && resolved.trigger > 0;
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between">
        <Label htmlFor={id} className="text-[12px] font-normal text-muted-foreground">
          {label}
        </Label>
        <MiniToggle label={`${label} trigger as`} value={leg.mode} items={TRIGGER_MODES} onChange={(mode) => onChange({ ...leg, mode, trigger: "" })} />
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <NumericInput
          id={id}
          decimals={leg.mode === "pct" ? PCT_DECIMALS : decimals}
          aria-invalid={error ? true : undefined}
          placeholder={leg.mode === "pct" ? "% from entry" : "Trigger price"}
          value={leg.trigger}
          onChange={(trigger) => onChange({ ...leg, trigger })}
          className={INPUT_CLASS}
        />
        <NumericInput
          decimals={decimals}
          aria-label={`${label} limit price, empty for market`}
          placeholder="Limit (market)"
          value={leg.limit}
          onChange={(limit) => onChange({ ...leg, limit })}
          className={INPUT_CLASS}
        />
      </div>
      {error ? (
        <p className="text-[11px] text-neg">{error}</p>
      ) : showResolved ? (
        <p className="tabular-nums text-[11px] text-muted-foreground">≈ {formatNumber(resolved.trigger, decimals)}</p>
      ) : null}
    </div>
  );
}

/** Tiny two-way unit switch (Price | %, $ | %). */
export function MiniToggle<T extends string>({
  label,
  value,
  onChange,
  items,
}: {
  label: string;
  value: T;
  onChange: (value: T) => void;
  items: { value: T; label: string }[];
}) {
  return (
    <ToggleGroup
      type="single"
      aria-label={label}
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      spacing={0}
      className="rounded-md bg-background/40 p-0.5"
    >
      {items.map((item) => (
        <ToggleGroupItem key={item.value} value={item.value} size="sm" className={MODE_ITEM_CLASS}>
          {item.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
