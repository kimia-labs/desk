import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { NumericInput } from "@/components/ui/numeric-input";
import { riskSize } from "@/lib/trading";
import { INPUT_CLASS, MiniToggle, PCT_DECIMALS } from "./TpslSection";

type RiskUnit = "usd" | "pct";

const RISK_UNITS: { value: RiskUnit; label: string }[] = [
  { value: "usd", label: "$" },
  { value: "pct", label: "%" },
];
const USD_DECIMALS = 2;
const MAX_RISK_PCT = 100;

/** Size from a stop and the $ (or % of available) you accept losing there; applying also sets the SL. */
export function RiskSizing({
  id,
  entry,
  available,
  lot,
  symbol,
  priceDecimals,
  onApply,
}: {
  id: string;
  entry: number;
  available: number;
  lot: number;
  symbol: string;
  priceDecimals: number;
  onApply: (size: number, stop: number) => void;
}) {
  const [stopInput, setStopInput] = useState("");
  const [riskInput, setRiskInput] = useState("");
  const [riskUnit, setRiskUnit] = useState<RiskUnit>("usd");
  const stop = Number(stopInput) || 0;
  const risk = Number(riskInput) || 0;
  const riskUsd = riskUnit === "usd" ? risk : (available * risk) / 100;
  const riskProblem = riskUnit === "pct" && risk > MAX_RISK_PCT ? `Risk must be at most ${MAX_RISK_PCT}%` : null;
  const size = !riskProblem && stop > 0 && entry > 0 ? riskSize({ entry, stop, riskUsd, lot }) : null;

  return (
    <div className="flex flex-col gap-1.5 border-t border-border/60 pt-3">
      <div className="flex items-center justify-between">
        <Label htmlFor={`${id}-stop`} className="text-[12px] font-normal text-muted-foreground">
          Size by risk
        </Label>
        <MiniToggle label="Risk as" value={riskUnit} items={RISK_UNITS} onChange={setRiskUnit} />
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <NumericInput id={`${id}-stop`} decimals={priceDecimals} placeholder="Stop price" value={stopInput} onChange={setStopInput} className={INPUT_CLASS} />
        <NumericInput
          decimals={riskUnit === "usd" ? USD_DECIMALS : PCT_DECIMALS}
          aria-label={riskUnit === "usd" ? "Risk in USD" : "Risk as % of available"}
          aria-invalid={riskProblem ? true : undefined}
          placeholder={riskUnit === "usd" ? "Risk $" : "Risk % of available"}
          value={riskInput}
          onChange={setRiskInput}
          className={INPUT_CLASS}
        />
      </div>
      <div className="flex items-center justify-between gap-2">
        {riskProblem ? (
          <span role="alert" className="text-[11px] text-neg">
            {riskProblem}
          </span>
        ) : (
          <span className="font-mono text-[11px] text-muted-foreground">{size === null ? "Size —" : `Size ${size} ${symbol}`}</span>
        )}
        <Button size="xs" variant="secondary" disabled={size === null} onClick={() => size !== null && onApply(size, stop)}>
          Apply
        </Button>
      </div>
    </div>
  );
}
