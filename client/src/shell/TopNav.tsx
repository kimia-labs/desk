import type { ReactNode } from "react";
import {
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLock,
  IconLockOpen,
  IconSearch,
  IconSettings,
} from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { NAV_CHIP } from "@/shell/navClasses";
import { NavBalance } from "@/shell/NavBalance";
import { PanicMenu } from "@/shell/PanicMenu";
import { WalletChip } from "@/shell/WalletChip";
import kimiaMark from "@/assets/brand/kimia-mark.png";

const openSearch = () => useUi.getState().set({ commandOpen: true });
const openSettings = () => useUi.getState().set({ settingsOpen: true });
const toggleSidebar = () => useSettings.getState().set({ sidebarOpen: !useSettings.getState().sidebarOpen });
const toggleLayoutLock = () => useBoards.getState().setEditMode(!useBoards.getState().editMode);

const LOGO = <img src={kimiaMark} alt="Desk" width={22} height={22} className="h-[22px] w-[22px] shrink-0" />;

export function TopNav() {
  return (
    <div data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-4">
      <div className="flex items-center gap-1.5">
        {LOGO}
        <SidebarToggle />
      </div>
      <button
        type="button"
        onClick={openSearch}
        aria-label="Search markets, widgets and boards (⌘K)"
        className={cn(NAV_CHIP, "w-[320px] gap-2.5 text-muted-foreground hover:text-foreground")}
      >
        <IconSearch className="h-4 w-4" aria-hidden />
        <span className="flex-1 text-left">Search markets, widgets…</span>
        <kbd className="rounded-md bg-panel-2 px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground">⌘K</kbd>
      </button>

      <div className="ml-auto flex items-center gap-2">
        <NavBalance />
        <WalletChip />
        <PanicMenu />
        <ShortcutTip label="Settings" keys="⌘,">
          <Button variant="ghost" size="icon" aria-label="Settings" onClick={openSettings} className="text-muted-foreground">
            <IconSettings aria-hidden />
          </Button>
        </ShortcutTip>
        <LayoutLock />
      </div>
    </div>
  );
}

function SidebarToggle() {
  const isOpen = useSettings((s) => s.sidebarOpen);
  return (
    <ShortcutTip label={isOpen ? "Collapse sidebar" : "Expand sidebar"} keys="⌘\">
      <Button
        variant="ghost"
        size="icon"
        aria-label={isOpen ? "Collapse sidebar (⌘\\)" : "Expand sidebar (⌘\\)"}
        aria-expanded={isOpen}
        onClick={toggleSidebar}
        className="text-muted-foreground"
      >
        {isOpen ? <IconLayoutSidebarLeftCollapse aria-hidden /> : <IconLayoutSidebarLeftExpand aria-hidden />}
      </Button>
    </ShortcutTip>
  );
}

/** editMode off = locked (default): drag/resize disabled. */
function LayoutLock() {
  const isUnlocked = useBoards((s) => s.editMode);
  return (
    <ShortcutTip label={isUnlocked ? "Lock layout" : "Unlock layout"} keys="⌘E">
      <Button
        variant="ghost"
        size="icon"
        aria-pressed={isUnlocked}
        aria-label={isUnlocked ? "Lock layout (⌘E)" : "Unlock layout (⌘E)"}
        onClick={toggleLayoutLock}
        className={cn("text-muted-foreground", isUnlocked ? "skeuo bg-panel text-foreground" : null)}
      >
        {isUnlocked ? <IconLockOpen aria-hidden /> : <IconLock aria-hidden />}
      </Button>
    </ShortcutTip>
  );
}

function ShortcutTip({ label, keys, children }: { label: string; keys: string; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent>
        {label} <kbd className="font-mono">{keys}</kbd>
      </TooltipContent>
    </Tooltip>
  );
}
