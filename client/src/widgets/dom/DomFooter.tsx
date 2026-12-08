import type { ReactNode } from "react";
import { formatNumber, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useSettings } from "@/store/settings";
import { formatCompact } from "./ladder";
import type { TradeSession } from "./volumeAtPrice";

const HIDDEN = "••••";
const SIZE_DECIMALS = 4;

/** Never colour-only: delta carries its sign. */
const signed = (n: number) => `${n < 0 ? "−" : "+"}${formatCompact(Math.abs(n))}`;

type Props = { position: number; orders: number; session: TradeSession; decimals: number; maxLeverage?: number; availableUsd?: number };

export function DomFooter({ position, orders, session, decimals, maxLeverage, availableUsd }: Props) {
  const hideBalances = useSettings((s) => s.hideBalances);
  const price = (p?: number) => (p === undefined ? "–" : formatNumber(p, decimals));
  const range = session.high === undefined || session.low === undefined ? undefined : session.high - session.low;
  const avail = availableUsd === undefined ? "–" : hideBalances ? HIDDEN : formatUsd(availableUsd);
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-0.5 border-t border-line py-1 pr-4 pl-2 font-mono text-[10px] uppercase tabular-nums text-muted-foreground">
      <span>
        Position <Value className={position > 0 ? "text-pos" : position < 0 ? "text-neg" : undefined}>{formatNumber(position, SIZE_DECIMALS)}</Value> · Orders <Value>{orders}</Value>
      </span>
      <span>
        V <Value>{formatCompact(session.volume)}</Value> Δ <Value className={session.delta > 0 ? "text-pos" : session.delta < 0 ? "text-neg" : undefined}>{signed(session.delta)}</Value> H <Value>{price(session.high)}</Value> L{" "}
        <Value>{price(session.low)}</Value> R <Value>{price(range)}</Value>
      </span>
      <span title="Desk trades cross margin; max leverage for this market">Cross · {maxLeverage ? `${maxLeverage}x` : "–"}</span>
      <span className="ml-auto">
        Avail. <Value>{avail}</Value>
      </span>
    </div>
  );
}

function Value({ className, children }: { className?: string; children: ReactNode }) {
  return <span className={cn("text-foreground", className)}>{children}</span>;
}
