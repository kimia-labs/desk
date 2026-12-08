import { formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { hasWallet, useAccount, useDesk, useTotalUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { BALANCE_MASK, NAV_CHIP } from "@/shell/navClasses";

const openPortfolio = () => useUi.getState().set({ view: "portfolio" });

/** Total (venues + wallet) + uPnL; opens the Portfolio page. Hidden without a wallet: the account menu offers Connect. */
export function NavBalance() {
  const isConnected = useAccount((s) => hasWallet(s.wallet));
  const isLoaded = useAccount((s) => s.desk !== null || s.walletBalances !== null);
  const totalUsd = useTotalUsd();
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
      className={cn(NAV_CHIP, "font-mono tabular-nums", isPortfolioOpen && "skeuo bg-panel-2")}
    >
      {!isLoaded ? (
        <span className="text-muted-foreground">—</span>
      ) : isHidden ? (
        <span>{BALANCE_MASK}</span>
      ) : (
        <>
          <span>{formatUsd(totalUsd)}</span>
          <span className={desk.uPnl >= 0 ? "text-pos" : "text-neg"}>{formatSignedUsd(desk.uPnl)}</span>
        </>
      )}
    </button>
  );
}
