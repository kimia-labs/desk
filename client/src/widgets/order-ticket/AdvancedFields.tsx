import type { Shape } from "@/gen";
import { formatNumber } from "@/lib/format";
import type { Rung } from "@/lib/trading";
import type { Venue } from "@/model";
import { CheckField, NumberField, Segmented } from "./fields";
import { RANGE_PRESETS_PCT, hasVenueTwap, isVenueTwap, type AdvancedDraft, type ClickSide, type TicketType } from "./orderTypes";
import { PCT_DECIMALS } from "./TpslSection";

type Patch = (patch: Partial<AdvancedDraft>) => void;
type Props = { id: string; type: TicketType; venue: Venue; draft: AdvancedDraft; onChange: Patch; /** tick decimals */ priceDecimals: number };

const COUNT_DECIMALS = 0;
const SKEW_DECIMALS = 2;

const SHAPES: { value: Shape; label: string }[] = [
  { value: "linear", label: "Linear" },
  { value: "cubic", label: "Cubic" },
  { value: "exponential", label: "Exp" },
];
const CLICK_SIDES: { value: ClickSide; label: string }[] = [
  { value: "auto", label: "Auto side" },
  { value: "buy", label: "Buy only" },
  { value: "sell", label: "Sell only" },
];
const FALLBACKS = [
  { value: "market", label: "Then market" },
  { value: "add_to_next", label: "Add to next" },
];
const RUN_BY: { value: AdvancedDraft["runBy"]; label: string }[] = [
  { value: "desk", label: "Run by Desk" },
  { value: "venue", label: "Run by Hyperliquid" },
];
const MAX_PREVIEW_RUNGS = 50;

/** The inputs a type adds on top of side / size / price. */
export function AdvancedFields(p: Props) {
  switch (p.type) {
    case "stop_limit":
    case "stop_market":
      return <StopFields {...p} />;
    case "click":
      return <ClickFields {...p} />;
    case "chase":
      return <ChaseFields {...p} />;
    case "twap":
    case "chase_twap":
      return <ScheduleFields {...p} />;
    case "swarm":
      return (
        <div className="grid grid-cols-2 items-end gap-2">
          <NumberField id={`${p.id}-lots`} label="Lots" decimals={COUNT_DECIMALS} value={p.draft.lots} onChange={(lots) => p.onChange({ lots })} />
          <CheckField id={`${p.id}-irregular`} label="Irregular sizes" checked={p.draft.irregular} onChange={(irregular) => p.onChange({ irregular })} />
        </div>
      );
    case "scale":
    case "scale_side":
      return <LadderFields {...p} />;
    default:
      return null;
  }
}

function StopFields({ id, type, draft, onChange, priceDecimals }: Props) {
  return (
    <div className="grid grid-cols-2 gap-2">
      <NumberField id={`${id}-trigger`} label="Trigger price (last)" decimals={priceDecimals} value={draft.trigger} onChange={(trigger) => onChange({ trigger })} />
      {type === "stop_limit" ? <NumberField id={`${id}-stop-limit`} label="Limit price" decimals={priceDecimals} value={draft.stopLimit} onChange={(stopLimit) => onChange({ stopLimit })} /> : null}
    </div>
  );
}

function ClickFields({ draft, onChange }: Props) {
  return (
    <div className="flex flex-col gap-1.5">
      <Segmented label="Click side" value={draft.clickSide} onChange={(v) => onChange({ clickSide: v as ClickSide })} items={CLICK_SIDES} />
      <p className="rounded-control bg-warn/10 px-3 py-2 text-[11px] text-warn">Armed: right-click the linked chart and pick a side. Each pick places a limit at that price.</p>
    </div>
  );
}

function ChaseToField({ id, draft, onChange }: Pick<Props, "id" | "draft" | "onChange">) {
  return (
    <div className="grid grid-cols-2 items-end gap-2">
      {draft.untilFill ? <span /> : <NumberField id={`${id}-chase-to`} label="Chase to" decimals={PCT_DECIMALS} value={draft.chaseToPct} onChange={(chaseToPct) => onChange({ chaseToPct })} suffix="%" />}
      <CheckField id={`${id}-until-fill`} label="Until filled" checked={draft.untilFill} onChange={(untilFill) => onChange({ untilFill })} />
    </div>
  );
}

function ChaseFields(p: Props) {
  return (
    <div className="flex flex-col gap-2">
      <ChaseToField {...p} />
      <NumberField id={`${p.id}-timeout`} label="Timeout (optional)" placeholder="None" decimals={COUNT_DECIMALS} value={p.draft.chaseTimeoutSecs} onChange={(chaseTimeoutSecs) => p.onChange({ chaseTimeoutSecs })} suffix="s" />
    </div>
  );
}

function ScheduleFields(p: Props) {
  const { id, type, draft, onChange, venue } = p;
  const runBy = type === "twap" && hasVenueTwap(venue) && (
    <>
      <Segmented label="Who runs the TWAP" value={draft.runBy} onChange={(v) => onChange({ runBy: v as AdvancedDraft["runBy"] })} items={RUN_BY} />
      <p className="text-[11px] text-muted-foreground">
        {draft.runBy === "venue" ? "Hyperliquid keeps it running when Desk is closed or locked." : "Desk must stay open and unlocked, or it waits."}
      </p>
    </>
  );
  if (isVenueTwap(type, draft, venue)) {
    return (
      <div className="flex flex-col gap-2">
        {runBy}
        <div className="grid grid-cols-2 items-end gap-2">
          <NumberField id={`${id}-minutes`} label="Duration" decimals={COUNT_DECIMALS} value={draft.minutes} onChange={(minutes) => onChange({ minutes })} suffix="min" />
          <CheckField id={`${id}-irregular`} label="Uneven timing" checked={draft.irregular} onChange={(irregular) => onChange({ irregular })} />
        </div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      {runBy}
      <div className="grid grid-cols-2 gap-2">
        <NumberField id={`${id}-lots`} label="Slices" decimals={COUNT_DECIMALS} value={draft.lots} onChange={(lots) => onChange({ lots })} />
        <NumberField id={`${id}-minutes`} label="Duration" value={draft.minutes} onChange={(minutes) => onChange({ minutes })} suffix="min" />
      </div>
      <div className="flex flex-wrap gap-x-4 gap-y-2">
        <CheckField id={`${id}-jitter`} label="Jitter" checked={draft.jitter} onChange={(jitter) => onChange({ jitter })} />
        <CheckField id={`${id}-irregular`} label="Irregular sizes" checked={draft.irregular} onChange={(irregular) => onChange({ irregular })} />
      </div>
      {type === "chase_twap" ? (
        <>
          <NumberField id={`${id}-chase-pct`} label="Chase duration (% of interval)" decimals={COUNT_DECIMALS} value={draft.chasePct} onChange={(chasePct) => onChange({ chasePct })} suffix="%" />
          <Segmented label="When a chase runs out" value={draft.fallback} onChange={(v) => onChange({ fallback: v as AdvancedDraft["fallback"] })} items={FALLBACKS} />
          <ChaseToField {...p} />
        </>
      ) : null}
    </div>
  );
}

function LadderFields({ id, type, draft, onChange, priceDecimals }: Props) {
  return (
    <div className="flex flex-col gap-2">
      <NumberField id={`${id}-orders`} label="Orders" decimals={COUNT_DECIMALS} value={draft.lots} onChange={(lots) => onChange({ lots })} />
      {type === "scale" ? (
        <div className="grid grid-cols-2 gap-2">
          <NumberField id={`${id}-price-a`} label="From price" decimals={priceDecimals} value={draft.priceA} onChange={(priceA) => onChange({ priceA })} />
          <NumberField id={`${id}-price-b`} label="To price" decimals={priceDecimals} value={draft.priceB} onChange={(priceB) => onChange({ priceB })} />
        </div>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-2">
            <NumberField id={`${id}-offset`} label="Quote offset" decimals={PCT_DECIMALS} value={draft.offsetPct} onChange={(offsetPct) => onChange({ offsetPct })} suffix="%" />
            <NumberField id={`${id}-range`} label="Percent range" decimals={PCT_DECIMALS} value={draft.rangePct} onChange={(rangePct) => onChange({ rangePct })} suffix="%" />
          </div>
          <div className="grid grid-cols-4 gap-1">
            {RANGE_PRESETS_PCT.map((pct) => (
              <button
                key={pct}
                type="button"
                tabIndex={-1}
                onClick={() => onChange({ rangePct: String(pct) })}
                className="h-7 rounded-md bg-fill-strong tabular-nums text-[11px] font-medium text-foreground transition-opacity hover:opacity-80"
              >
                {pct}%
              </button>
            ))}
          </div>
        </>
      )}
      <CurveField id={`${id}-price-curve`} label="Price distribution" shape={draft.priceShape} skew={draft.priceSkew} onChange={(priceShape, priceSkew) => onChange({ priceShape, priceSkew })} />
      <CurveField id={`${id}-size-curve`} label="Size distribution" shape={draft.sizeShape} skew={draft.sizeSkew} onChange={(sizeShape, sizeSkew) => onChange({ sizeShape, sizeSkew })} />
    </div>
  );
}

function CurveField({ id, label, shape, skew, onChange }: { id: string; label: string; shape: Shape; skew: string; onChange: (shape: Shape, skew: string) => void }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="text-[11px] text-muted-foreground">{label}</span>
      <div className="grid grid-cols-[1fr_5rem] items-end gap-2">
        <Segmented label={label} value={shape} onChange={(v) => onChange(v as Shape, skew)} items={SHAPES} />
        {shape === "linear" ? <span /> : <NumberField id={`${id}-skew`} label="Skew 0–1" decimals={SKEW_DECIMALS} value={skew} onChange={(s) => onChange(shape, s)} />}
      </div>
    </div>
  );
}

/** Scale / Scale Side preview: each rung's price and size, nearest the market last for Scale. */
export function LadderPreview({ rungs, decimals, symbol }: { rungs: Rung[]; decimals: number; symbol: string }) {
  if (rungs.length === 0) return null;
  return (
    <div className="max-h-40 overflow-auto rounded-control bg-background/40 p-2" aria-label="Ladder preview">
      <table className="w-full tabular-nums text-[11px]">
        <thead className="text-muted-foreground">
          <tr>
            <th className="text-left font-normal">#</th>
            <th className="text-right font-normal">Price</th>
            <th className="text-right font-normal">Size {symbol}</th>
          </tr>
        </thead>
        <tbody>
          {rungs.slice(0, MAX_PREVIEW_RUNGS).map((r, i) => (
            <tr key={i}>
              <td className="text-muted-foreground">{i + 1}</td>
              <td className="text-right">{formatNumber(r.price, decimals)}</td>
              <td className="text-right">{r.size}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
