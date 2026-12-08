import { STATUS_DOT } from "@/components/market";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type VenueAccount } from "@/model";

/** One venue's account: status, equity, margin, uPnL. Sidebar tile popover + navbar balance popover. */
export function VenueSummary({ account }: { account: VenueAccount }) {
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <span className={cn("h-2 w-2 rounded-full", STATUS_DOT[account.status])} aria-hidden />
        <span className="text-[13px] font-medium">{VENUE_LABEL[account.venue]}</span>
        <span className="ml-auto text-[11px] text-muted-foreground capitalize">{account.status}</span>
      </div>
      <Stat label="Equity" value={formatUsd(account.equityUsd)} />
      <Stat label="Collateral" value={formatUsd(account.collateralUsd ?? 0)} />
      <Stat label="Margin used" value={formatUsd(account.marginUsedUsd ?? 0)} />
      <Stat label="uPnL" value={formatSignedUsd(account.uPnl)} tone={account.uPnl >= 0 ? "text-pos" : "text-neg"} />
      <Stat label="Positions" value={String(account.positions.length)} />
    </div>
  );
}

function Stat({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="flex justify-between text-[12px]">
      <span className="text-muted-foreground">{label}</span>
      <span className={cn("font-mono tabular-nums", tone)}>{value}</span>
    </div>
  );
}
