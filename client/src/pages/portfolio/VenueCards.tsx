import { IconWallet } from "@tabler/icons-react";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { formatNumber, formatSignedUsd, formatUsd, shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue, type VenueAccount, type VenueStatus } from "@/model";
import { hasFunds } from "@/store/ui";
import { useAccount, useWalletUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { useUi, type VenueGate } from "@/store/ui";
import { FundsButtons } from "@/overlays/FundsDialog";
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

/** Wallet card first (where deposits come from), then one card per venue. */
export function VenueCards({ venues }: { venues: VenueAccount[] }) {
  return (
    <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
      <WalletCard />
      {venues.map((account) => (
        <VenueCard key={account.venue} account={account} />
      ))}
    </div>
  );
}

/** What the wallet itself holds, outside every venue: Deposit moves its SOL and USDC in. */
function WalletCard() {
  const hidden = useSettings((s) => s.hideBalances);
  const wallet = useWalletUsd();
  const tokensLoaded = useAccount((s) => s.walletTokens !== null);
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const amount = (value: number | null | undefined, format: (v: number) => string) => (value == null ? "—" : maskAmount(format(value), hidden));
  return (
    <section aria-label="Wallet" className="flex flex-col gap-3 rounded-panel bg-panel p-4 text-[12px]">
      <header className="flex items-center gap-2">
        <IconWallet className="h-[18px] w-[18px] text-muted-foreground" aria-hidden />
        <h3 className="text-[13px] font-medium">Wallet</h3>
        {pubkey && <span className="ml-auto font-mono text-muted-foreground">{shortKey(pubkey)}</span>}
      </header>
      <div>
        <p className="text-muted-foreground">Value</p>
        <p className="tabular-nums text-[18px] font-semibold">{amount(wallet.usd, formatUsd)}</p>
      </div>
      <dl className="grid grid-cols-2 gap-x-4 gap-y-1">
        <Stat label="USDC" value={amount(wallet.usdc, formatUsd)} />
        <Stat label="SOL" value={amount(wallet.sol, (v) => formatNumber(v, 4))} />
        <Stat label="Other tokens" value={amount(tokensLoaded ? wallet.tokensUsd : null, formatUsd)} />
      </dl>
      <p className="mt-auto text-muted-foreground">Not trading yet: deposit to a venue to use it.</p>
    </section>
  );
}

export function VenueCard({ account }: { account: VenueAccount }) {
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
        <p className="tabular-nums text-[18px] font-semibold">{amount(account.equityUsd)}</p>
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
      {hasFunds(account.venue) && <FundsButtons venue={account.venue} className="mt-auto" />}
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
      <dd className={cn("tabular-nums", className)}>{value}</dd>
    </div>
  );
}

