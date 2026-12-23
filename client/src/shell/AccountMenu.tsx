import { useState } from "react";
import { toast } from "sonner";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { VenueCard } from "@/pages/portfolio/VenueCards";
import { IconChevronDown, IconCopy, IconLogout, IconSend, IconWallet } from "@tabler/icons-react";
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
import { totalText, useAccount, useDesk, useTotalUsd } from "@/store/account";
import { useSettings } from "@/store/settings";
import { openSend, openSettings } from "@/store/ui";
import { disconnectWallet, switchWallet } from "@/overlays/settings/walletActions";
import { BALANCE_MASK, NAV_CHIP } from "@/shell/navClasses";
import { WalletBalanceRows } from "@/shell/WalletBalanceRows";

const openWalletSettings = () => openSettings("wallet");

/** `name · $X`: switch wallet, wallet key + copy, per-venue equity, Settings › Wallet, Disconnect. */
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
  const wallets = useAccount((s) => s.wallet.wallets);
  const name = wallets.find((w) => w.active)?.name;
  const desk = useDesk();
  const total = useTotalUsd();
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
          {isWatchOnly && <span className="h-2 w-2 rounded-full bg-warn" aria-hidden />}
          <span className="max-w-32 truncate">{name ?? "Wallet"}</span>
          {/* narrow windows: the portfolio chip already shows this total */}
          <span className="tabular-nums max-xl:hidden">· {isHidden ? BALANCE_MASK : totalText(total)}</span>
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
        {!isWatchOnly && (
          <DropdownMenuItem onSelect={openSend} className="text-[12px]">
            <IconSend aria-hidden /> Send…
          </DropdownMenuItem>
        )}
        {wallets.length > 1 && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuLabel className="text-[11px]">Switch wallet</DropdownMenuLabel>
            {wallets.filter((w) => !w.active).map((w) => (
              <DropdownMenuItem key={w.id} onSelect={() => void switchWallet(w)} className="text-[12px]">
                <span className="truncate">{w.name}</span>
                <span className="ml-auto font-mono text-muted-foreground">{shortKey(w.pubkey)}</span>
              </DropdownMenuItem>
            ))}
          </>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="text-[11px]">Equity by venue</DropdownMenuLabel>
        {/* Jupiter Predict is custodial per bet: no collateral account to show or fund */}
        {desk.venues
          .filter((v) => v.venue !== "jupiter_predict")
          .map((v) => (
            <DropdownMenuItem key={v.venue} onSelect={() => setOpenVenue(v.venue)} className="text-[12px]">
              <VenueLogo venue={v.venue} size={14} />
              {VENUE_LABEL[v.venue]}
              <span className="ml-auto tabular-nums">{usd(v.equityUsd)}</span>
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
