import { formatPct, formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Desk } from "@/model";
import { useTotalUsd, useWalletUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { maskAmount, returnFraction } from "@/pages/portfolio/portfolioMath";

/** Total value (venues + wallet) and open PnL summed across venues. */
export function EquitySummary({ desk }: { desk: Desk }) {
  const hidden = useSettings((s) => s.hideBalances);
  const totalUsd = useTotalUsd();
  const walletUsd = useWalletUsd()?.totalUsd ?? 0;
  const pct = returnFraction(desk.totalEquityUsd, desk.uPnl);
  const tone = desk.uPnl >= 0 ? "text-pos" : "text-neg";
  return (
    <div className="flex flex-col gap-1">
      <p className="text-[12px] text-muted-foreground">Total value · venues + wallet</p>
      <p className="font-mono text-[28px] leading-tight font-semibold tabular-nums">{maskAmount(formatUsd(totalUsd), hidden)}</p>
      <p className="text-[12px] text-muted-foreground">
        In venues <span className="font-mono text-foreground tabular-nums">{maskAmount(formatUsd(desk.totalEquityUsd), hidden)}</span>
        {" · "}In wallet <span className="font-mono text-foreground tabular-nums">{maskAmount(formatUsd(walletUsd), hidden)}</span>
        {" · "}uPnL{" "}
        <span className={cn("font-mono tabular-nums", tone)}>
          {maskAmount(formatSignedUsd(desk.uPnl), hidden)}
          {pct !== null && <span className="ml-1 opacity-80">({formatPct(pct)})</span>}
        </span>
      </p>
    </div>
  );
}
