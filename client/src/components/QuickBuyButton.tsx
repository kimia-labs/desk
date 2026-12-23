import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { source } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { quickBuy } from "@/lib/spotTrade";
import { usePoll } from "@/lib/usePoll";
import { useSettings } from "@/store/settings";
import { SAFETY_POLL_MS, SafetyCounts } from "@/widgets/token-safety/SafetyBadge";
import { buyBlock, checks, counts } from "@/widgets/token-safety/safety";
import { usePriorityText } from "@/widgets/order-ticket/spot/SwapSettings";

/** One-click buy for a feed row; renders nothing until the user picks an amount. */
export function QuickBuyButton({ mint, ticker }: { mint: string; ticker: string }) {
  const usd = useSettings((s) => s.quickBuyUsd);
  const [isBuying, setIsBuying] = useState(false);
  if (usd === null) return null;
  const buy = async () => {
    setIsBuying(true);
    await quickBuy({ mint, ticker });
    setIsBuying(false);
  };
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button size="sm" variant="secondary" aria-label={`Buy $${formatNumber(usd, 0)} of ${ticker} now`} disabled={isBuying} onClick={() => void buy()} className="h-6 min-w-[6ch] shrink-0 px-2 tabular-nums text-[11px]">
          {isBuying ? "…" : `$${formatNumber(usd, 0)}`}
        </Button>
      </TooltipTrigger>
      <TooltipContent side="left" className="flex-col items-start">
        <Terms />
        <Safety mint={mint} />
      </TooltipContent>
    </Tooltip>
  );
}

function Terms() {
  const slippageBps = useSettings((s) => s.spotSlippageBps);
  const priority = usePriorityText();
  return (
    <span>
      Buys at once, no review. Max slippage {slippageBps / 100}%, priority fee: {priority}.
    </span>
  );
}

/** Mounted with the tooltip, so a feed of 100 rows doesn't spend credits on 100 checks. */
function Safety({ mint }: { mint: string }) {
  const { data, error } = usePoll(() => source.tokenSafety(mint), SAFETY_POLL_MS, [mint]);
  if (!data) return <span className="text-muted-foreground">{error ? "Safety check didn't load: buying is blocked." : "Checking safety…"}</span>;
  const list = checks(data);
  const block = buyBlock(data);
  const unknown = list.filter((c) => c.level === "unknown").map((c) => c.label);
  return (
    <>
      <SafetyCounts {...counts(list)} />
      {block && <span className="text-neg">Blocked: {block}.</span>}
      {unknown.length > 0 && <span className="text-muted-foreground">Unknown: {unknown.join(", ")}</span>}
    </>
  );
}
