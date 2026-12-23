import { formatSignedUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { TOTAL_PARTIAL, hasWallet, totalText, useAccount, useDesk, useTotalUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { BALANCE_MASK, NAV_CHIP } from "@/shell/navClasses";

const openPortfolio = () => useUi.getState().set({ view: "portfolio" });

/** Total (venues + wallet) + uPnL; opens the Portfolio page. Hidden without a wallet: the account menu offers Connect. */
export function NavBalance() {
  const isConnected = useAccount((s) => hasWallet(s.wallet));
  const total = useTotalUsd();
  const isHidden = useSettings((s) => s.hideBalances);
  const isPortfolioOpen = useUi((s) => s.view === "portfolio");
  const desk = useDesk();
  if (!isConnected) return null;

  return (
    <button
      type="button"
      onClick={openPortfolio}
      aria-label="Open portfolio"
      aria-pressed={isPortfolioOpen}
      className={cn(NAV_CHIP, "tabular-nums", isPortfolioOpen && "skeuo bg-seg")}
    >
      {total.usd === null ? (
        <span className="text-muted-foreground">—</span>
      ) : isHidden ? (
        <span>{BALANCE_MASK}</span>
      ) : (
        <>
          <span title={total.isPartial ? TOTAL_PARTIAL : undefined}>{totalText(total)}</span>
          <span className={desk.uPnl >= 0 ? "text-pos" : "text-neg"}>{formatSignedUsd(desk.uPnl)}</span>
        </>
      )}
    </button>
  );
}
