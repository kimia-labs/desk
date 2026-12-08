import { useState } from "react";
import { toast } from "sonner";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { VenueCard } from "@/pages/portfolio/VenueCards";
import { IconChevronDown, IconCopy, IconLogout, IconWallet } from "@tabler/icons-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { VenueLogo } from "@/components/market";
import { formatUsd, shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Venue } from "@/model";
import { useAccount, useDesk, useTotalUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { openSettings } from "@/store/ui";
import { disconnectWallet } from "@/overlays/settings/walletActions";
import { BALANCE_MASK, NAV_CHIP } from "@/shell/navClasses";
import { WalletBalanceRows } from "@/shell/WalletBalanceRows";

/** One local wallet for now; the label is ready for more. */
const ACCOUNT_COUNT = 1;

const openWalletSettings = () => openSettings("wallet");

/** `1 account · $X`: wallet key + copy, per-venue equity, Settings › Wallet, Disconnect. */
export function AccountMenu() {
  const wallet = useAccount((s) => s.wallet);
  const walletLoaded = useAccount((s) => s.walletLoaded);

  if (!walletLoaded) {
    return (
      <span role="status" className={cn(NAV_CHIP, "text-muted-foreground")}>
        Loading wallet…
      </span>
    );
  }
  if (wallet.kind === "none" || !wallet.pubkey) {
    return (
      <button type="button" onClick={openWalletSettings} className={NAV_CHIP}>
        {wallet.saved ? `Reconnect ${shortKey(wallet.saved)}` : "Connect wallet"}
      </button>
    );
  }
  return <ConnectedMenu pubkey={wallet.pubkey} isWatchOnly={wallet.kind === "watch_only"} />;
}

function ConnectedMenu({ pubkey, isWatchOnly }: { pubkey: string; isWatchOnly: boolean }) {
  const desk = useDesk();
  const totalUsd = useTotalUsd();
  const [openVenue, setOpenVenue] = useState<Venue | null>(null);
  const openAccount = desk.venues.find((v) => v.venue === openVenue);
  const isHidden = useSettings((s) => s.hideBalances);
  const usd = (value: number) => (isHidden ? BALANCE_MASK : formatUsd(value));
  const copyKey = async () => {
    await navigator.clipboard.writeText(pubkey);
    toast.success("Public key copied");
  };

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button type="button" aria-label="Account menu" className={cn(NAV_CHIP, "tabular-nums")}>
          <span className={cn("h-2 w-2 rounded-full", isWatchOnly ? "bg-warn" : "bg-pos")} aria-hidden />
          {ACCOUNT_COUNT} account · <span className="font-mono">{usd(totalUsd)}</span>
          <IconChevronDown className="h-3.5 w-3.5 text-muted-foreground" aria-hidden />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-64">
        <DropdownMenuLabel className="text-[11px]">{isWatchOnly ? "Watch-only wallet" : "Wallet"}</DropdownMenuLabel>
        <DropdownMenuItem onSelect={copyKey}>
          <IconWallet aria-hidden />
          <span className="font-mono">{shortKey(pubkey)}</span>
          <IconCopy className="ml-auto" aria-label="Copy public key" />
        </DropdownMenuItem>
        <WalletBalanceRows isHidden={isHidden} />
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="text-[11px]">Equity by venue</DropdownMenuLabel>
        {/* Jupiter Predict is custodial per bet: no collateral account to show or fund */}
        {desk.venues
          .filter((v) => v.venue !== "jupiter_predict")
          .map((v) => (
            <DropdownMenuItem key={v.venue} onSelect={() => setOpenVenue(v.venue)} className="text-[12px]">
              <VenueLogo venue={v.venue} size={14} />
              {VENUE_LABEL[v.venue]}
              <span className="ml-auto font-mono tabular-nums">{usd(v.equityUsd)}</span>
            </DropdownMenuItem>
          ))}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={openWalletSettings}>Settings › Wallet</DropdownMenuItem>
        <DropdownMenuItem variant="destructive" onSelect={() => void disconnectWallet()}>
          <IconLogout aria-hidden /> Disconnect
        </DropdownMenuItem>
      </DropdownMenuContent>
      <Dialog open={openAccount !== undefined} onOpenChange={(o) => !o && setOpenVenue(null)}>
        <DialogContent className="p-0 sm:max-w-sm" aria-describedby={undefined}>
          <DialogTitle className="sr-only">{openAccount ? VENUE_LABEL[openAccount.venue] : "Venue"}</DialogTitle>
          {openAccount && <VenueCard account={openAccount} />}
        </DialogContent>
      </Dialog>
    </DropdownMenu>
  );
}
