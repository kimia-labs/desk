import { useState, type FormEvent, type ReactNode } from "react";
import { IconPlus, IconX } from "@tabler/icons-react";
import { RemoveStopDialog } from "@/components/RemoveStopDialog";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Switch } from "@/components/ui/switch";
import { formatNumber } from "@/lib/format";
import { TPSL_LABEL, findTpslRows, removeTpsl, setTpsl, type TpslLeg } from "@/lib/tradeActions";
import { decimal, stepDecimals, tpslTrigger, type PerpSide, type TpslKind } from "@/lib/trading";
import { cn } from "@/lib/utils";
import type { Position, TpSl } from "@/model";
import { useAccount } from "@/store/account";
import { marketById } from "@/store/market";
import { tpslError } from "@/widgets/positions/positionMath";
import { PCT_DECIMALS } from "@/widgets/order-ticket/TpslSection";
import { liqOfHeld } from "@/widgets/order-ticket/liq";
import { exitWarning } from "@/lib/trading";
import { ConfirmDialog } from "@/components/ConfirmDialog";

const INPUT_CLASS = "h-7 tabular-nums text-[12px]";

const LEG_KIND: Record<TpslLeg, TpslKind> = { takeProfit: "tp", stopLoss: "sl" };

const LEGS: TpslLeg[] = ["takeProfit", "stopLoss"];
const DEFAULT_DECIMALS = 2;

/** Empty trigger = keep the current one; empty limit = market when triggered. */
type Draft = { trigger: string; limit: string };
type Drafts = Record<TpslLeg, Draft>;
type ResolvedLeg = { changed: boolean; error: string | null; trigger?: number; tpsl?: TpSl };

const marketName = (p: Position) => marketById(`${p.venue}:${p.symbol}`)?.name ?? p.symbol;

function priceDecimals(p: Position) {
  const market = marketById(`${p.venue}:${p.symbol}`);
  return stepDecimals(market?.tick, market?.decimals ?? DEFAULT_DECIMALS);
}

function initialDrafts(p: Position): Drafts {
  const orders = useAccount.getState().desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const limitOf = (leg: TpslLeg) => {
    const [row] = findTpslRows(orders, p, leg);
    return row?.orderType.endsWith("_limit") && row.price !== undefined ? String(row.price) : "";
  };
  return { takeProfit: { trigger: "", limit: limitOf("takeProfit") }, stopLoss: { trigger: "", limit: limitOf("stopLoss") } };
}

const limitError = (limit: string) => (limit === "" || Number(limit) > 0 ? null : "Limit must be above 0");

function typedTrigger(p: Position, leg: TpslLeg, typed: string, byPct: boolean) {
  if (typed === "") return p[leg];
  return byPct ? tpslTrigger(p.entry, Number(typed), p.side as PerpSide, LEG_KIND[leg]) : Number(typed);
}

function resolveLeg(p: Position, leg: TpslLeg, draft: Draft, initialLimit: string, byPct: boolean, decimals: number): ResolvedLeg {
  const changed = draft.trigger !== "" || draft.limit !== initialLimit;
  const raw = typedTrigger(p, leg, draft.trigger, byPct);
  if (!changed) return { changed, error: null, trigger: raw };
  if (raw === undefined) return { changed, error: "Enter a trigger price" };
  const trigger = Number(decimal(raw, decimals));
  const error = tpslError(leg, trigger, p.mark, p.side) ?? limitError(draft.limit);
  if (error) return { changed, error, trigger };
  const limitPrice = draft.limit === "" ? null : decimal(Number(draft.limit), decimals);
  return { changed, error: null, trigger, tpsl: { triggerPrice: String(trigger), limitPrice } };
}

/** Why the legs about to be saved need an explicit confirm, or null. */
export function exitNote(p: Position, legs: Partial<Record<TpslLeg, TpSl>>): string | null {
  const parsed = (leg?: TpSl) => leg && { trigger: Number(leg.triggerPrice), limit: leg.limitPrice === null ? undefined : Number(leg.limitPrice) };
  return exitWarning({ side: p.side, price: p.mark, than: "mark", liqs: [liqOfHeld(p)], takeProfit: parsed(legs.takeProfit), stopLoss: parsed(legs.stopLoss) });
}

/** Trigger price (or "— +") opening the TP/SL editor, plus ✕ to remove a set leg. */
export function TpslCell({ position, leg }: { position: Position; leg: TpslLeg }) {
  const [confirming, setConfirming] = useState(false);
  // an exit that came with an entry can cover part of the position only
  const partial = useAccount((s) => findTpslRows(s.desk?.venues.flatMap((v) => v.openOrders) ?? [], position, leg)[0]?.triggerPrice);
  const trigger = position[leg] ?? partial;
  const isPartial = position[leg] === undefined && partial !== undefined;
  const label = `${TPSL_LABEL[leg]} ${marketName(position)} ${position.side}`;
  return (
    <span className="inline-flex items-center gap-0.5">
      <TpslPopover position={position}>
        <button
          type="button"
          title={isPartial ? "Covers only part of this position" : undefined}
          aria-label={trigger === undefined ? `Add ${label}` : `Edit ${label}`}
          className={cn("rounded px-1 tabular-nums hover:bg-panel-2", trigger === undefined ? "text-muted-foreground" : null)}
        >
          {trigger === undefined ? (
            <span className="inline-flex items-center gap-1">
              — <IconPlus className="size-3" aria-hidden />
            </span>
          ) : (
            `${formatNumber(trigger, priceDecimals(position))}${isPartial ? " part" : ""}`
          )}
        </button>
      </TpslPopover>
      {trigger === undefined ? null : (
        <Button size="icon-xs" variant="ghost" aria-label={`Remove ${label}`} className="text-muted-foreground" onClick={() => (leg === "stopLoss" ? setConfirming(true) : void removeTpsl(position, leg))}>
          <IconX aria-hidden />
        </Button>
      )}
      <RemoveStopDialog open={confirming} onOpenChange={setConfirming} market={marketName(position)} onConfirm={() => void removeTpsl(position, leg)} />
    </span>
  );
}

function TpslPopover({ position, children }: { position: Position; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align="end" className="w-72 text-[12px]">
        <TpslForm position={position} onSaved={() => setOpen(false)} />
      </PopoverContent>
    </Popover>
  );
}

function TpslForm({ position, onSaved }: { position: Position; onSaved: () => void }) {
  const decimals = priceDecimals(position);
  const [initial] = useState(() => initialDrafts(position));
  const [drafts, setDrafts] = useState(initial);
  const [byPct, setByPct] = useState(false);
  const [saving, setSaving] = useState(false);

  const resolved = Object.fromEntries(
    LEGS.map((leg) => [leg, resolveLeg(position, leg, drafts[leg], initial[leg].limit, byPct, decimals)]),
  ) as Record<TpslLeg, ResolvedLeg>;
  const changedLegs = LEGS.filter((leg) => resolved[leg].changed);
  const canSave = !saving && changedLegs.length > 0 && changedLegs.every((leg) => resolved[leg].error === null);

  const edit = (leg: TpslLeg, patch: Partial<Draft>) => setDrafts((d) => ({ ...d, [leg]: { ...d[leg], ...patch } }));
  const [confirming, setConfirming] = useState(false);
  const note = exitNote(position, Object.fromEntries(changedLegs.map((leg) => [leg, resolved[leg].tpsl])));
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (note && canSave) return setConfirming(true);
    void save();
  };
  const save = async () => {
    if (!canSave) return;
    setSaving(true);
    const saved = await setTpsl(position, Object.fromEntries(changedLegs.map((leg) => [leg, resolved[leg].tpsl])));
    setSaving(false);
    if (saved) onSaved();
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3">
      <div className="flex justify-between text-muted-foreground">
        <span>
          Entry <span className="tabular-nums text-foreground">{formatNumber(position.entry, decimals)}</span>
        </span>
        <span>
          Mark <span className="tabular-nums text-foreground">{formatNumber(position.mark, decimals)}</span>
        </span>
      </div>
      {LEGS.map((leg) => (
        <LegFields
          key={leg}
          leg={leg}
          draft={drafts[leg]}
          resolved={resolved[leg]}
          current={position[leg]}
          byPct={byPct}
          decimals={decimals}
          onChange={(patch) => edit(leg, patch)}
        />
      ))}
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-2">
          <Switch id="tpsl-pct" checked={byPct} onCheckedChange={setByPct} />
          <Label htmlFor="tpsl-pct" className="text-[12px]">
            % from entry
          </Label>
        </div>
        <Button type="submit" size="sm" disabled={!canSave}>
          {saving ? "Saving…" : "Save"}
        </Button>
      </div>
      <ConfirmDialog open={confirming} onOpenChange={setConfirming} title="Check the price" description={`${note}. Save it anyway?`} confirmLabel="Save anyway" onConfirm={() => void save()} />
    </form>
  );
}

type LegFieldsProps = {
  leg: TpslLeg;
  draft: Draft;
  resolved: ResolvedLeg;
  current?: number;
  byPct: boolean;
  decimals: number;
  onChange: (patch: Partial<Draft>) => void;
};

function LegFields({ leg, draft, resolved, current, byPct, decimals, onChange }: LegFieldsProps) {
  const label = TPSL_LABEL[leg];
  const triggerHint = current === undefined ? "Trigger price" : formatNumber(current, decimals);
  const pctPreview = byPct && draft.trigger !== "" ? resolved.trigger : undefined;
  return (
    <div className="flex flex-col gap-1">
      <span className="font-medium">{label}</span>
      <div className="flex gap-1.5">
        <NumericInput
          decimals={byPct ? PCT_DECIMALS : decimals}
          aria-label={`${label} trigger ${byPct ? "% from entry" : "price"}`}
          aria-invalid={resolved.error !== null}
          placeholder={byPct ? "% from entry" : triggerHint}
          value={draft.trigger}
          onChange={(trigger) => onChange({ trigger })}
          className={INPUT_CLASS}
        />
        <NumericInput
          decimals={decimals}
          aria-label={`${label} limit price (optional)`}
          placeholder="Limit (market)"
          value={draft.limit}
          onChange={(limit) => onChange({ limit })}
          className={INPUT_CLASS}
        />
      </div>
      {resolved.error ? (
        <p role="alert" className="text-[11px] text-neg">
          {resolved.error}
        </p>
      ) : pctPreview !== undefined ? (
        <p className="text-[11px] text-muted-foreground">≈ {formatNumber(pctPreview, decimals)}</p>
      ) : null}
    </div>
  );
}
