import { formatPct, formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Desk } from "@/model";
import { TOTAL_PARTIAL, useTotalUsd, useWalletUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { maskAmount, returnFraction } from "@/pages/portfolio/portfolioMath";

/** Total value (venues + wallet) and open PnL summed across venues. */
export function EquitySummary({ desk }: { desk: Desk }) {
  const hidden = useSettings((s) => s.hideBalances);
  const total = useTotalUsd();
  const wallet = useWalletUsd();
  const pct = returnFraction(desk.totalEquityUsd, desk.uPnl);
  const tone = desk.uPnl >= 0 ? "text-pos" : "text-neg";
  return (
    <div className="flex flex-col gap-1">
      <p className="text-[12px] text-muted-foreground">Total value · venues + wallet</p>
      <p className="tabular-nums text-[28px] leading-tight font-semibold">{total.usd === null ? "—" : maskAmount(formatUsd(total.usd), hidden)}</p>
      <p className="text-[12px] text-muted-foreground">
        In venues <span className="tabular-nums text-foreground">{maskAmount(formatUsd(desk.totalEquityUsd), hidden)}</span>
        {" · "}In wallet <span className="tabular-nums text-foreground">{wallet.usd === null ? "—" : maskAmount(formatUsd(wallet.usd), hidden)}</span>
        {" · "}uPnL{" "}
        <span className={cn("tabular-nums", tone)}>
          {maskAmount(formatSignedUsd(desk.uPnl), hidden)}
          {pct !== null && <span className="ml-1 opacity-80">({formatPct(pct)})</span>}
        </span>
      </p>
      {total.isPartial && <p role="status" className="text-[11px] text-warn">Partial. {TOTAL_PARTIAL}.</p>}
      {wallet.unpriced > 0 && (
        <p className="text-[11px] text-muted-foreground">{wallet.unpriced === 1 ? "1 token without a price is" : `${wallet.unpriced} tokens without a price are`} not counted.</p>
      )}
    </div>
  );
}
