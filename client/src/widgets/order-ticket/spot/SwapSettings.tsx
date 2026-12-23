import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Switch } from "@/components/ui/switch";
import { toErrorDto } from "@/data/source";
import { NumericInput } from "@/components/ui/numeric-input";
import { Label } from "@/components/ui/label";
import type { PriorityLevel } from "@/gen";
import { formatNumber, formatUsd } from "@/lib/format";
import { LAMPORTS_PER_SOL, MAX_PRIORITY_SOL, MAX_SLIPPAGE_BPS, WARN_SLIPPAGE_BPS } from "@/lib/spotTrade";
import { useSolUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { DEFAULT_TIP_LAMPORTS, MIN_TIP_LAMPORTS, refreshSwapProtection, setSwapProtection, useSwapProtection } from "@/store/swapProtection";
import { Segmented } from "../fields";

const CUSTOM = "custom";
const SLIPPAGE_PRESETS = [50, 100, 300];
const SLIPPAGE_ITEMS = [...SLIPPAGE_PRESETS.map((bps) => ({ value: String(bps), label: `${bps / 100}%` })), { value: CUSTOM, label: "Custom" }];
const FEE_ITEMS = [
  { value: "off", label: "Off" },
  { value: "auto", label: "Auto" },
  { value: "fast", label: "Fast" },
];
const MIN_SLIPPAGE_PCT = 0.01;
const MIN_PRIORITY_SOL = 0.00001;

/** Number saved as soon as it is in range; an out-of-range draft shows its error and goes away on blur. */
function SavedNumber({ id, label, unit, value, min, max, decimals, onSave }: { id: string; label: string; unit: string; value: number; min: number; max: number; decimals: number; onSave: (n: number) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const change = (text: string) => {
    setDraft(text);
    const n = Number(text);
    if (n >= min && n <= max) onSave(n);
  };
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-2">
      <Label htmlFor={id} className="text-[11px] font-normal text-muted-foreground">
        {label} ({unit})
      </Label>
      <NumericInput id={id} decimals={decimals} min={min} max={max} value={draft ?? String(value)} onChange={change} onBlur={() => setDraft(null)} className="h-7 w-24 text-right tabular-nums" />
    </div>
  );
}

/** "up to 0.002 SOL ($0.29)": the cap Rust enforces on the signed tx, not an estimate. The tip when protected. */
export function usePriorityText() {
  const { level, maxLamports } = useSettings((s) => s.spotFee);
  const tip = useSwapProtection((s) => s.tip);
  const solUsd = useSolUsd();
  const text = (lamports: number) => {
    const sol = lamports / LAMPORTS_PER_SOL;
    return `${sol} SOL${solUsd ? ` (${formatUsd(sol * solUsd, 4)})` : ""}`;
  };
  if (tip != null) return text(tip);
  return level === "off" ? "None" : `up to ${text(maxLamports)}`;
}

const change = (tip: number | null) => void setSwapProtection(tip).catch((e: unknown) => toast.error(toErrorDto(e).message));

/** One switch for every swap Desk makes: ticket, quick buy, pairs, limit orders and copies. */
function Protection({ id }: { id: string }) {
  const tip = useSwapProtection((s) => s.tip);
  const cost = usePriorityText();
  useEffect(() => void refreshSwapProtection().catch(() => {}), []);
  return (
    <>
      <div className="mt-1 flex items-center justify-between">
        <Label htmlFor={`${id}-protect`} className="text-[12px] font-normal text-muted-foreground">
          Protect from bots
        </Label>
        <Switch id={`${id}-protect`} checked={tip != null} disabled={tip === undefined} onCheckedChange={(on) => change(on ? DEFAULT_TIP_LAMPORTS : null)} />
      </div>
      {tip != null && (
        <>
          <SavedNumber id={`${id}-tip`} label="Tip per swap" unit="SOL" decimals={6} value={tip / LAMPORTS_PER_SOL} min={MIN_TIP_LAMPORTS / LAMPORTS_PER_SOL} max={MAX_PRIORITY_SOL} onSave={(sol) => change(Math.round(sol * LAMPORTS_PER_SOL))} />
          <p className="text-muted-foreground">
            Every swap goes only to Jito, for a tip of {cost} instead of a priority fee. If Jito doesn't take it, the swap fails and no tip is paid. Desk never sends it the public way.
          </p>
        </>
      )}
    </>
  );
}

/** Slippage and priority fee for every spot trade, saved. */
export function SwapSettings({ id }: { id: string }) {
  const bps = useSettings((s) => s.spotSlippageBps);
  const fee = useSettings((s) => s.spotFee);
  const isProtected = useSwapProtection((s) => s.tip != null);
  const [isCustom, setIsCustom] = useState(!SLIPPAGE_PRESETS.includes(bps));
  const set = useSettings.getState().set;
  const pickSlippage = (v: string) => {
    setIsCustom(v === CUSTOM);
    if (v !== CUSTOM) set({ spotSlippageBps: Number(v) });
  };
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-muted-foreground">Max slippage</span>
      <Segmented label="Max slippage" value={isCustom ? CUSTOM : String(bps)} onChange={pickSlippage} items={SLIPPAGE_ITEMS} />
      {isCustom && (
        <SavedNumber id={`${id}-slippage`} label="Custom slippage" unit="%" decimals={2} value={bps / 100} min={MIN_SLIPPAGE_PCT} max={MAX_SLIPPAGE_BPS / 100} onSave={(pct) => set({ spotSlippageBps: Math.round(pct * 100) })} />
      )}
      {bps > WARN_SLIPPAGE_BPS && <p className="text-warn">At {formatNumber(bps / 100)}% you can get that much less than quoted, and bots look for trades like this.</p>}
      <Protection id={id} />
      {!isProtected && <span className="mt-1 text-muted-foreground">Priority fee</span>}
      {!isProtected && <Segmented label="Priority fee" value={fee.level} onChange={(level) => set({ spotFee: { ...fee, level: level as PriorityLevel } })} items={FEE_ITEMS} />}
      {!isProtected && fee.level !== "off" && (
        <SavedNumber id={`${id}-fee`} label="Never pay more than" unit="SOL" decimals={6} value={fee.maxLamports / LAMPORTS_PER_SOL} min={MIN_PRIORITY_SOL} max={MAX_PRIORITY_SOL} onSave={(sol) => set({ spotFee: { ...fee, maxLamports: Math.round(sol * LAMPORTS_PER_SOL) } })} />
      )}
    </div>
  );
}
