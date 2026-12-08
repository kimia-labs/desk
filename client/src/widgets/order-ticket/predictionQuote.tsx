import { useEffect, useState } from "react";
import { IconAlertTriangle } from "@tabler/icons-react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { source } from "@/data/source";
import { formatCents, formatNumber, formatUsd } from "@/lib/format";
import type { PredictionQuote, Side } from "@/model";

const DEBOUNCE_MS = 250;
const REFRESH_MS = 5_000;

/** Venue fee preview for a USD buy. Debounced on input, refreshed every 5 s; undefined while empty or on error (never blocks the order). */
export function usePredictionQuote(symbol: string, outcome: Side, amountUsd: number, isEnabled: boolean) {
  const [quote, setQuote] = useState<PredictionQuote>();
  const isActive = isEnabled && amountUsd > 0;

  useEffect(() => {
    if (!isActive) return setQuote(undefined);
    let isCurrent = true;
    const load = () =>
      source.predictionQuote(symbol, "buy", outcome, { unit: "usd", value: amountUsd.toFixed(2) }).then(
        (q) => isCurrent && setQuote(q),
        () => isCurrent && setQuote(undefined),
      );
    const debounce = setTimeout(load, DEBOUNCE_MS);
    const refresh = setInterval(load, REFRESH_MS);
    return () => {
      isCurrent = false;
      clearTimeout(debounce);
      clearInterval(refresh);
    };
  }, [symbol, outcome, amountUsd, isActive]);

  return quote;
}

/** String rows for the review dialog. */
export function predictionQuoteRows(q: PredictionQuote): [string, string][] {
  return [
    ["Contracts", `${formatNumber(q.contracts, 2)} @ ${formatCents(q.avgPrice)}`],
    ["Fee", formatUsd(q.feeUsd)],
    ["Total", formatUsd(q.totalUsd)],
    ...(q.slippageBps > 0 ? [["Slippage", `${formatNumber(q.slippageBps / 100, 2)}%`] as [string, string]] : []),
    ["Max payout", formatUsd(q.maxPayoutUsd)],
  ];
}

/** Ticket summary: same rows, fee split in a tooltip, thin-book warning. */
export function PredictionQuotePreview({ quote }: { quote: PredictionQuote }) {
  return (
    <>
      {predictionQuoteRows(quote).map(([k, v]) => (
        <div key={k} className="flex items-baseline justify-between">
          <dt className="text-muted-foreground">{k}</dt>
          {k === "Fee" ? (
            <Tooltip>
              <TooltipTrigger asChild>
                <dd tabIndex={0} className="cursor-help font-mono tabular-nums underline decoration-dotted underline-offset-2">
                  {v}
                </dd>
              </TooltipTrigger>
              <TooltipContent className="font-mono tabular-nums">
                Jupiter {formatUsd(quote.protocolFeeUsd)} · Polymarket {formatUsd(quote.venueFeeUsd)}
              </TooltipContent>
            </Tooltip>
          ) : (
            <dd className={k === "Max payout" ? "font-mono text-[14px] font-semibold text-pos tabular-nums" : "font-mono tabular-nums"}>{v}</dd>
          )}
        </div>
      ))}
      {quote.partial && (
        <p role="alert" className="flex items-center gap-1.5 text-[11px] text-warn">
          <IconAlertTriangle className="h-3.5 w-3.5" aria-hidden />
          Book too thin: only part of this amount fills
        </p>
      )}
    </>
  );
}
