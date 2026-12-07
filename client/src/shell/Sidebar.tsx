import type { ReactNode } from "react";
import { motion } from "motion/react";
import { IconSettings, IconWallet } from "@tabler/icons-react";
import { Sidebar, SidebarBody, SidebarLink } from "@/components/ui/sidebar";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { STATUS_DOT, VENUE_LOGO } from "@/components/market";
import { formatSignedUsd, formatUsd, shortKey } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type VenueAccount } from "@/model";
import { useAccount, useDesk } from "@/store/account";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { addWidgetToBoard } from "@/overlays/WidgetPalette";
import kimiaMark from "@/assets/brand/kimia-mark.png";

const ICON = "h-6 w-6 shrink-0 text-neutral-400";
const TILE = "h-12 gap-3 rounded-2xl p-0 hover:bg-panel";

const openSettings = () => useUi.getState().set({ settingsOpen: true });

/** App chrome, independent of boards (Layout.md). Prefs persist in settings, not boards. */
export function DeskSidebar() {
  const open = useSettings((s) => s.sidebarOpen);
  const hiddenVenues = useSettings((s) => s.hiddenVenues);
  const setOpen = (next: boolean | ((o: boolean) => boolean)) =>
    useSettings.getState().set({ sidebarOpen: typeof next === "function" ? next(open) : next });
  const desk = useDesk();
  const wallet = useAccount((s) => s.wallet);

  return (
    <Sidebar open={open} setOpen={setOpen}>
      <SidebarBody className="gap-3 bg-transparent px-3 dark:bg-transparent">
        <Logo open={open} onToggle={() => setOpen(!open)} />

        <div className="flex flex-1 flex-col gap-2 overflow-x-hidden overflow-y-auto">
          {desk.venues
            .filter((v) => !hiddenVenues.includes(v.venue))
            .map((account) => (
              <VenueTile key={account.venue} account={account} />
            ))}

          <div className="my-2 h-px shrink-0 bg-line" />

          <SidebarLink
            className={TILE}
            onClick={openSettings}
            link={{
              label: wallet.pubkey ? shortKey(wallet.pubkey) : "Connect wallet",
              href: "#",
              icon: <TileIcon><IconWallet className={ICON} aria-hidden /></TileIcon>,
            }}
          />
          <SidebarLink
            className={TILE}
            onClick={openSettings}
            link={{ label: "Settings", href: "#", icon: <TileIcon><IconSettings className={ICON} aria-hidden /></TileIcon> }}
          />
        </div>
      </SidebarBody>
    </Sidebar>
  );
}

function VenueTile({ account }: { account: VenueAccount }) {
  const name = VENUE_LABEL[account.venue];
  const openPositions = () => {
    const board = useBoards.getState().boards.find((b) => b.id === useBoards.getState().activeBoardId);
    if (!board?.widgets.some((w) => w.type === "positions")) addWidgetToBoard("positions");
  };

  return (
    <Popover>
      <PopoverTrigger asChild>
        <SidebarLink
          className={TILE}
          aria-label={`${name} account`}
          link={{
            label: name,
            href: "#",
            icon: (
              <TileIcon>
                <img src={VENUE_LOGO[account.venue]} alt="" width={26} height={26} className="h-[26px] w-[26px] rounded-md" />
              </TileIcon>
            ),
          }}
        />
      </PopoverTrigger>
      <PopoverContent side="right" align="start" className="flex w-64 flex-col gap-2">
        <div className="flex items-center gap-2">
          <span className={cn("h-2 w-2 rounded-full", STATUS_DOT[account.status])} aria-hidden />
          <span className="text-[13px] font-medium">{name}</span>
          <span className="ml-auto text-[11px] text-muted-foreground capitalize">{account.status}</span>
        </div>
        <Stat label="Equity" value={formatUsd(account.equityUsd)} />
        <Stat label="Collateral" value={formatUsd(account.collateralUsd ?? 0)} />
        <Stat label="Margin used" value={formatUsd(account.marginUsedUsd ?? 0)} />
        <Stat label="uPnL" value={formatSignedUsd(account.uPnl)} tone={account.uPnl >= 0 ? "text-pos" : "text-neg"} />
        <Stat label="Positions" value={String(account.positions.length)} />
        <Button variant="secondary" size="sm" onClick={openPositions}>
          Open positions widget
        </Button>
      </PopoverContent>
    </Popover>
  );
}

function Stat({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="flex justify-between text-[12px]">
      <span className="text-muted-foreground">{label}</span>
      <span className={cn("font-mono", tone)}>{value}</span>
    </div>
  );
}

function Logo({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-label={open ? "Collapse sidebar (⌘\\)" : "Expand sidebar (⌘\\)"}
      aria-expanded={open}
      className="flex h-14 shrink-0 items-center gap-3 rounded-full text-left"
    >
      <span className="flex h-12 w-12 shrink-0 items-center justify-center rounded-full bg-neutral-950 transition-colors duration-150 hover:bg-black">
        <img src={kimiaMark} alt="" width={24} height={24} className="h-6 w-6" />
      </span>
      {open && (
        <motion.span initial={{ opacity: 0 }} animate={{ opacity: 1 }} className="text-[17px] font-semibold whitespace-pre">
          Desk
        </motion.span>
      )}
    </button>
  );
}

function TileIcon({ children }: { children: ReactNode }) {
  return <span className="flex h-12 w-12 shrink-0 items-center justify-center">{children}</span>;
}
