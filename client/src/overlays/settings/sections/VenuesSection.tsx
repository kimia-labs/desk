import { useEffect, useState } from "react";
import { IconBuildingBank, IconCash, IconExternalLink, IconKey, IconPlugConnected, IconTicket, IconWorld } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { STATUS_DOT, VenueLogo } from "@/components/market";
import { HyperliquidKey } from "@/components/HyperliquidKey";
import { PacificaBetaCode } from "@/components/PacificaBetaCode";
import { source } from "@/data/source";
import type { HyperliquidCheck } from "@/gen";
import { shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PHOENIX_RENT_NOTE, activatePhoenix, approvePacificaKey, openHyperliquidFunds, refreshHyperliquid, unlinkHyperliquid } from "@/lib/venueSetup";
import { VENUE_LABEL, type Venue, type VenueAccount } from "@/model";
import { useAccount, useDesk } from "@/store/account";
import { useUi } from "@/store/ui";
import { FundsButtons } from "@/overlays/FundsDialog";
import { SettingRow } from "@/overlays/settings/SettingRow";
import { AutoCancelRow, PhoenixFeeRow } from "@/overlays/settings/sections/VenueOrderRows";

const GEO_HINT: Record<Venue, string> = {
  phoenix: "Restricted in your region",
  pacifica: "Restricted in your region",
  hyperliquid: "Restricted in your region",
  jupiter_predict: "Buying restricted in your region. Selling and claiming still work.",
  solana: "Restricted in your region",
};

const STATUS_HINT: Record<VenueAccount["status"], string> = {
  ok: "Connected",
  stale: "Stale",
  disconnected: "Not connected",
  needs_key: "Needs a trading key",
};


export function VenuesSection() {
  const desk = useDesk();
  const wallet = useAccount((s) => s.wallet);
  const gates = useUi((s) => s.venueGates);
  const canSign = wallet.kind === "key";
  const [renewing, setRenewing] = useState(false);
  const isSettingUp = !wallet.hyperliquid || Boolean(wallet.hyperliquidPending) || renewing;
  useEffect(() => setRenewing(false), [wallet.hyperliquid, wallet.hyperliquidPending]);
  const signHint = canSign ? undefined : wallet.kind === "watch_only" ? "Watch-only wallet can't sign" : "Connect a wallet first";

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
      <SettingRow icon={IconCash} title="Pacifica funds" description="USDC collateral. Deposit min 10 USDC; withdraw has a $1 fee. Touch ID or password every time.">
        <FundsButtons venue="pacifica" />
      </SettingRow>
      <SettingRow icon={IconPlugConnected} title="Phoenix account" description={PHOENIX_RENT_NOTE}>
        <Button variant="secondary" size="sm" disabled={!canSign} title={signHint} onClick={activatePhoenix}>Activate</Button>
      </SettingRow>
      <SettingRow icon={IconCash} title="Phoenix funds" description="USDC or SOL collateral for Phoenix perps">
        <FundsButtons venue="phoenix" />
      </SettingRow>
      <PhoenixFeeRow />
      <SettingRow
        icon={IconKey}
        title="Hyperliquid API wallet"
        description={
          wallet.hyperliquid ? (
            <>
              Linked · {shortKey(wallet.hyperliquid)}
              <HyperliquidApproval key={`${wallet.hyperliquid} ${wallet.hyperliquidPending}`} />
            </>
          ) : (
            "Trades your Hyperliquid account with a key that can't withdraw"
          )
        }
        isStacked={isSettingUp}
      >
        {isSettingUp ? (
          <HyperliquidKey />
        ) : (
          <span className="flex gap-2">
            <Button variant="secondary" size="sm" onClick={() => setRenewing(true)}>
              Replace key
            </Button>
            <Button variant="secondary" size="sm" onClick={unlinkHyperliquid}>
              Unlink
            </Button>
          </span>
        )}
      </SettingRow>
      {wallet.hyperliquid && (
        <SettingRow
          icon={IconCash}
          title="Hyperliquid funds"
          description="Deposits and withdrawals need the wallet you use on Hyperliquid, which Desk never holds. Balances update when you come back."
        >
          <span className="flex gap-2">
            <Button variant="secondary" size="sm" onClick={openHyperliquidFunds}>
              Deposit or withdraw <IconExternalLink aria-hidden />
            </Button>
            <Button variant="secondary" size="sm" onClick={() => void refreshHyperliquid()}>
              Refresh
            </Button>
          </span>
        </SettingRow>
      )}
      <AutoCancelRow />
      <SettingRow
        icon={IconWorld}
        title="Jupiter Predict region"
        description="Buying is blocked in some regions (e.g. US, South Korea, Australia). Selling and claiming still work."
      />
    </>
  );
}

/** Asks once whether the linked API wallet still works, and until when. */
function HyperliquidApproval() {
  const [check, setCheck] = useState<HyperliquidCheck>();
  useEffect(() => {
    // a key waiting for approval is HyperliquidKey's to check
    if (useAccount.getState().wallet.hyperliquidPending) return;
    // unreachable venue: say nothing rather than guess
    source.hyperliquidCheck().then(setCheck, () => {});
  }, []);
  if (check?.state === "linked" && check.expiresAt) return ` · approved until ${new Date(check.expiresAt).toLocaleDateString()}`;
  if (check?.state === "expired") return <span role="alert" className="text-warn"> · Its approval expired or was removed. Replace the key to keep trading.</span>;
  return null;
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
