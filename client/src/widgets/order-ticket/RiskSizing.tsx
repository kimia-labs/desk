import { CoinIcon } from "@/components/market";
import { formatUsd } from "@/lib/format";
import type { Market } from "@/model";
import { sizeText } from "@/lib/bestVenue";
import { AmountField } from "./fields";
import { MiniToggle, PCT_DECIMALS } from "./TpslSection";
import type { RiskDraft, RiskResult, RiskUnit } from "./riskSize";

const RISK_UNITS: { value: RiskUnit; label: string }[] = [
  { value: "usd", label: "$" },
  { value: "pct", label: "%" },
];
const USD_DECIMALS = 2;
const RISK_CHIPS: Record<RiskUnit, number[]> = { usd: [25, 50, 100, 250], pct: [0.5, 1, 2, 3] };

type Props = {
  id: string;
  market: Market;
  draft: RiskDraft;
  onChange: (draft: RiskDraft) => void;
  /** Also the order's stop-loss. */
  stop: string;
  onStop: (stop: string) => void;
  priceDecimals: number;
  result: RiskResult;
  note: string | null;
};

/** Size from what the trade may lose and its stop: the ticket sends this size with that stop-loss. */
export function RiskSizing({ id, market, draft, onChange, stop, onStop, priceDecimals, result, note }: Props) {
  const isPct = draft.unit === "pct";
  return (
    <div className="flex flex-col gap-3">
      <AmountField
        id={`${id}-risk`}
        label="Risk at the stop, with fees"
        aside={isPct && result.riskUsd > 0 ? formatUsd(result.riskUsd) : undefined}
        value={draft.input}
        placeholder="0"
        onChange={(input) => onChange({ ...draft, input })}
        step={isPct ? 0.5 : 5}
        decimals={isPct ? PCT_DECIMALS : USD_DECIMALS}
        suffix={<MiniToggle label="Risk in dollars or % of the account" value={draft.unit} items={RISK_UNITS} onChange={(unit) => onChange({ unit, input: "" })} />}
        chips={RISK_CHIPS[draft.unit].map((n) => ({ label: isPct ? `${n}%` : `$${n}`, onClick: () => onChange({ ...draft, input: String(n) }) }))}
      />
      <AmountField
        id={`${id}-risk-stop`}
        label="Stop price"
        value={stop}
        placeholder="0"
        onChange={onStop}
        step={market.tick}
        decimals={priceDecimals}
        suffix={<span className="text-muted-foreground">USD</span>}
      />
      <div className="flex items-center justify-between gap-2" aria-live="polite">
        <span className="shrink-0 text-muted-foreground">Size</span>
        {result.problem ? (
          <span className="text-right text-[11px] text-muted-foreground">{result.problem}</span>
        ) : (
          <span className="flex items-center gap-1.5 tabular-nums text-[13px] font-medium">
            <CoinIcon symbol={market.symbol} src={market.image} size={14} />
            {sizeText(result.size, market)} {market.symbol}
          </span>
        )}
      </div>
      {note && (
        <p role="alert" className="text-[11px] text-warn">
          {note}.
        </p>
      )}
    </div>
  );
}
