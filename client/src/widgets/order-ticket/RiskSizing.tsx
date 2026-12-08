import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { riskSize } from "@/lib/trading";
import { INPUT_CLASS, MiniToggle } from "./TpslSection";

type RiskUnit = "usd" | "pct";

const RISK_UNITS: { value: RiskUnit; label: string }[] = [
  { value: "usd", label: "$" },
  { value: "pct", label: "%" },
];

/** Size from a stop and the $ (or % of available) you accept losing there; applying also sets the SL. */
export function RiskSizing({
  id,
  entry,
  available,
  lot,
  symbol,
  onApply,
}: {
  id: string;
  entry: number;
  available: number;
  lot: number;
  symbol: string;
  onApply: (size: number, stop: number) => void;
}) {
  const [stopInput, setStopInput] = useState("");
  const [riskInput, setRiskInput] = useState("");
  const [riskUnit, setRiskUnit] = useState<RiskUnit>("usd");
  const stop = Number(stopInput) || 0;
  const risk = Number(riskInput) || 0;
  const riskUsd = riskUnit === "usd" ? risk : (available * risk) / 100;
  const size = stop > 0 && entry > 0 ? riskSize({ entry, stop, riskUsd, lot }) : null;

  return (
    <div className="flex flex-col gap-1.5 border-t border-border/60 pt-3">
      <div className="flex items-center justify-between">
        <Label htmlFor={`${id}-stop`} className="text-[12px] font-normal text-muted-foreground">
          Size by risk
        </Label>
        <MiniToggle label="Risk as" value={riskUnit} items={RISK_UNITS} onChange={setRiskUnit} />
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <Input id={`${id}-stop`} inputMode="decimal" autoComplete="off" placeholder="Stop price" value={stopInput} onChange={(e) => setStopInput(e.target.value)} className={INPUT_CLASS} />
        <Input
          inputMode="decimal"
          autoComplete="off"
          aria-label={riskUnit === "usd" ? "Risk in USD" : "Risk as % of available"}
          placeholder={riskUnit === "usd" ? "Risk $" : "Risk % of available"}
          value={riskInput}
          onChange={(e) => setRiskInput(e.target.value)}
          className={INPUT_CLASS}
        />
      </div>
      <div className="flex items-center justify-between gap-2">
        <span className="font-mono text-[11px] text-muted-foreground">{size === null ? "Size —" : `Size ${size} ${symbol}`}</span>
        <Button size="xs" variant="secondary" disabled={size === null} onClick={() => size !== null && onApply(size, stop)}>
          Apply
        </Button>
      </div>
    </div>
  );
}
