import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Separator } from "@/components/ui/separator";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { hasWallet, useAccount, useDesk } from "@/store/account";
import { NAV_CHIP } from "@/shell/navClasses";
import { VenueSummary } from "@/shell/VenueSummary";

/** Desk equity + uPnL with a per-venue popover. Hidden without a wallet: WalletChip offers Connect. */
export function NavBalance() {
  const isConnected = useAccount((s) => hasWallet(s.wallet));
  const isLoaded = useAccount((s) => s.desk !== null);
  const desk = useDesk();
  if (!isConnected) return null;

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button type="button" aria-label="Desk balance by venue" className={cn(NAV_CHIP, "font-mono tabular-nums")}>
          {isLoaded ? (
            <>
              <span>{formatUsd(desk.totalEquityUsd)}</span>
              <span className={desk.uPnl >= 0 ? "text-pos" : "text-neg"}>{formatSignedUsd(desk.uPnl)}</span>
            </>
          ) : (
            <span className="text-muted-foreground">—</span>
          )}
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="flex w-64 flex-col gap-3">
        {desk.venues.map((account, i) => (
          <div key={account.venue} className="flex flex-col gap-3">
            {i > 0 ? <Separator /> : null}
            <VenueSummary account={account} />
          </div>
        ))}
      </PopoverContent>
    </Popover>
  );
}
