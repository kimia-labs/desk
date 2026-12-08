import { useState } from "react";
import { IconBuildingBank, IconCash, IconKey, IconPlugConnected, IconTicket, IconWorld } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PACIFICA_DEPOSIT_BLOCKED, PHOENIX_RENT_NOTE, activatePhoenix, approvePacificaKey } from "@/lib/venueSetup";
import { VENUE_LABEL, type Venue, type VenueAccount } from "@/model";
import { useAccount, useDesk } from "@/store/account";
import { useUi } from "@/store/ui";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { PacificaWithdrawForm, PhoenixFundsDialog, type FundsDirection } from "@/overlays/settings/sections/VenueFunds";

const GEO_HINT: Record<Venue, string> = {
  phoenix: "Restricted in your region",
  pacifica: "Restricted in your region",
  jupiter_predict: "Buying restricted in your region. Selling and claiming still work.",
};

const STATUS_HINT: Record<VenueAccount["status"], string> = {
  ok: "Connected",
  stale: "Stale",
  disconnected: "Not connected",
  needs_key: "Needs a trading key",
};

const FUNDS_DIRECTIONS: FundsDirection[] = ["deposit", "withdraw"];

export function VenuesSection() {
  const desk = useDesk();
  const wallet = useAccount((s) => s.wallet);
  const gates = useUi((s) => s.venueGates);
  const canSign = wallet.kind === "key";
  const signHint = canSign ? undefined : wallet.kind === "watch_only" ? "Watch-only wallet can't sign" : "Connect a wallet first";
  const [funds, setFunds] = useState<FundsDirection | null>(null);

  return (
    <>
      {desk.venues.map((v) => (
        <VenueStatusRow key={v.venue} account={v} isGeoBlocked={gates[v.venue] === "geo_blocked"} />
      ))}
      <SettingRow
        icon={IconKey}
        title="Pacifica trading key"
        description={wallet.pacificaAgent ? `Approved · ${shortKey(wallet.pacificaAgent)}` : "Lets Desk sign Pacifica orders without asking your main key"}
      >
        <Button variant="secondary" size="sm" disabled={!canSign} title={signHint} onClick={approvePacificaKey}>
          {wallet.pacificaAgent ? "Re-approve" : "Approve trading key"}
        </Button>
      </SettingRow>
      <SettingRow
        icon={IconTicket}
        title="Pacifica beta code"
        description={gates.pacifica === "beta_required" ? "Pacifica says this wallet needs beta access" : "Only if Pacifica asks for one"}
      >
        <PacificaBetaCode disabled={!canSign} />
      </SettingRow>
      <SettingRow icon={IconCash} title="Pacifica deposit" description={PACIFICA_DEPOSIT_BLOCKED}>
        <Button variant="secondary" size="sm" disabled title={PACIFICA_DEPOSIT_BLOCKED}>Deposit</Button>
      </SettingRow>
      <SettingRow icon={IconCash} title="Pacifica withdraw" description="USDC to your main wallet. $1 fee, Touch ID or password every time.">
        <PacificaWithdrawForm disabled={!canSign} />
      </SettingRow>
      <SettingRow icon={IconPlugConnected} title="Phoenix account" description={PHOENIX_RENT_NOTE}>
        <Button variant="secondary" size="sm" disabled={!canSign} title={signHint} onClick={activatePhoenix}>Activate</Button>
      </SettingRow>
      <SettingRow icon={IconCash} title="Phoenix funds" description="USDC or SOL collateral for Phoenix perps">
        <span className="flex gap-2">
          {FUNDS_DIRECTIONS.map((d) => (
            <Button key={d} variant="secondary" size="sm" disabled={!canSign} title={signHint} onClick={() => setFunds(d)}>
              {d === "deposit" ? "Deposit" : "Withdraw"}
            </Button>
          ))}
        </span>
      </SettingRow>
      <PhoenixFundsDialog direction={funds} onClose={() => setFunds(null)} />
      <SettingRow
        icon={IconWorld}
        title="Jupiter Predict region"
        description="Buying is blocked in some regions (e.g. US, South Korea, Australia). Selling and claiming still work."
      />
    </>
  );
}

function VenueStatusRow({ account, isGeoBlocked }: { account: VenueAccount; isGeoBlocked: boolean }) {
  return (
    <SettingRow
      icon={IconBuildingBank}
      title={VENUE_LABEL[account.venue]}
      description={isGeoBlocked ? GEO_HINT[account.venue] : STATUS_HINT[account.status]}
    >
      <span className="flex items-center gap-2">
        {isGeoBlocked && (
          <Button variant="secondary" size="xs" onClick={() => useUi.getState().setVenueGate(account.venue, null)}>Retry</Button>
        )}
        <span className={cn("h-2 w-2 rounded-full", STATUS_DOT[account.status])} aria-hidden />
        <VenueLogo venue={account.venue} size={18} />
      </span>
    </SettingRow>
  );
}
