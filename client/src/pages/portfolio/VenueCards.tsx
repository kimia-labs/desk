import { Button } from "@/components/ui/button";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { formatSignedUsd, formatUsd } from "@/lib/format";
import { PACIFICA_DEPOSIT_BLOCKED } from "@/lib/venueSetup";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue, type VenueAccount, type VenueStatus } from "@/model";
import { useAccount, canTrade } from "@/store/account";
import { useSettings } from "@/store/settings";
import { openSettings, useUi, type VenueGate } from "@/store/ui";
import { maskAmount } from "@/pages/portfolio/portfolioMath";

const STATUS_LABEL: Record<VenueStatus, string> = {
  ok: "Connected",
  stale: "Stale",
  disconnected: "Disconnected",
  needs_key: "Needs key",
};

const GATE_LABEL: Record<VenueGate, string> = {
  geo_blocked: "Region blocked",
  not_onboarded: "Not activated",
  beta_required: "Beta code needed",
};

type FundsAction = { label: string; blockedReason?: string };

/** Funds moves each venue supports; the forms live in Settings → Venues. */
const FUNDS_ACTIONS: Record<Venue, FundsAction[]> = {
  pacifica: [{ label: "Deposit", blockedReason: PACIFICA_DEPOSIT_BLOCKED }, { label: "Withdraw" }],
  phoenix: [{ label: "Deposit" }, { label: "Withdraw" }],
  jupiter_predict: [],
};

const openVenueSettings = () => openSettings("venues");

export function VenueCards({ venues }: { venues: VenueAccount[] }) {
  return (
    <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
      {venues.map((account) => (
        <VenueCard key={account.venue} account={account} />
      ))}
    </div>
  );
}

function VenueCard({ account }: { account: VenueAccount }) {
  const hidden = useSettings((s) => s.hideBalances);
  const amount = (usd: number | undefined) => (usd === undefined ? "—" : maskAmount(formatUsd(usd), hidden));
  return (
    <section aria-label={VENUE_LABEL[account.venue]} className="flex flex-col gap-3 rounded-panel bg-panel p-4 text-[12px]">
      <header className="flex items-center gap-2">
        <VenueLogo venue={account.venue} size={18} />
        <h3 className="text-[13px] font-medium">{VENUE_LABEL[account.venue]}</h3>
        <VenueStatusBadge venue={account.venue} status={account.status} />
      </header>
      <div>
        <p className="text-muted-foreground">Equity</p>
        <p className="font-mono text-[18px] font-semibold tabular-nums">{amount(account.equityUsd)}</p>
      </div>
      <dl className="grid grid-cols-2 gap-x-4 gap-y-1">
        <Stat label="Collateral" value={amount(account.collateralUsd)} />
        <Stat label="Available" value={amount(account.availableUsd)} />
        <Stat label="Margin used" value={amount(account.marginUsedUsd)} />
        <Stat
          label="uPnL"
          value={maskAmount(formatSignedUsd(account.uPnl), hidden)}
          className={account.uPnl >= 0 ? "text-pos" : "text-neg"}
        />
      </dl>
      <FundsButtons venue={account.venue} />
    </section>
  );
}

function VenueStatusBadge({ venue, status }: { venue: Venue; status: VenueStatus }) {
  const gate = useUi((s) => s.venueGates[venue]);
  const label = gate ? GATE_LABEL[gate] : STATUS_LABEL[status];
  return (
    <span className="ml-auto flex items-center gap-1.5 text-muted-foreground">
      <span aria-hidden className={cn("h-2 w-2 rounded-full", gate ? "bg-warn" : STATUS_DOT[status])} />
      {label}
    </span>
  );
}

function Stat({ label, value, className }: { label: string; value: string; className?: string }) {
  return (
    <div className="flex justify-between gap-2">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className={cn("font-mono tabular-nums", className)}>{value}</dd>
    </div>
  );
}

function FundsButtons({ venue }: { venue: Venue }) {
  const canSign = useAccount((s) => canTrade(s.wallet));
  const actions = FUNDS_ACTIONS[venue];
  if (actions.length === 0) return null;
  return (
    <div className="mt-auto flex gap-2">
      {actions.map(({ label, blockedReason }) => (
        <Button
          key={label}
          size="sm"
          variant="secondary"
          className="flex-1"
          disabled={!canSign || blockedReason !== undefined}
          title={blockedReason ?? (canSign ? `${label} in Settings → Venues` : "Connect a wallet that can sign")}
          onClick={openVenueSettings}
        >
          {label}
        </Button>
      ))}
    </div>
  );
}
