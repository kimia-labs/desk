import { useRef, useState } from "react";
import {
  IconChevronDown,
  IconEye,
  IconEyeOff,
  IconFlask,
  IconKeyboard,
  IconListCheck,
  IconSettings,
  IconVolume,
  IconVolumeOff,
} from "@tabler/icons-react";
import { openBacktestWindow } from "@/backtest/openWindow";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { openGuide } from "@/shell/GuideStrip";
import { HotkeysPopover } from "@/shell/HotkeysPopover";
import { useSettings } from "@/store/settings";
import { openSettings } from "@/store/ui";

const toggleHideBalances = () => useSettings.getState().set({ hideBalances: !useSettings.getState().hideBalances });
const toggleFillSound = () => useSettings.getState().set({ fillSound: !useSettings.getState().fillSound });

/** The top bar's less-used controls, by name. */
export function MoreMenu() {
  const isHidden = useSettings((s) => s.hideBalances);
  const isSoundOn = useSettings((s) => s.fillSound);
  const [isHotkeysOpen, setHotkeysOpen] = useState(false);
  // the popover opens once the menu has let go of focus, or that focus change would close it
  const pendingHotkeys = useRef(false);
  const openPendingHotkeys = (e: Event) => {
    if (!pendingHotkeys.current) return;
    e.preventDefault();
    pendingHotkeys.current = false;
    setHotkeysOpen(true);
  };

  return (
    <HotkeysPopover open={isHotkeysOpen} onOpenChange={setHotkeysOpen}>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost">
            More <IconChevronDown className="size-3.5" aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-52" onCloseAutoFocus={openPendingHotkeys}>
          <DropdownMenuItem onSelect={toggleHideBalances}>
            {isHidden ? <IconEye aria-hidden /> : <IconEyeOff aria-hidden />}
            {isHidden ? "Show balances" : "Hide balances"}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={toggleFillSound}>
            {isSoundOn ? <IconVolumeOff aria-hidden /> : <IconVolume aria-hidden />}
            {isSoundOn ? "Mute fill sound" : "Unmute fill sound"}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={openBacktestWindow}>
            <IconFlask aria-hidden /> Backtest
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={openGuide}>
            <IconListCheck aria-hidden /> First trade guide
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => (pendingHotkeys.current = true)}>
            <IconKeyboard aria-hidden /> Hotkeys
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => openSettings()}>
            <IconSettings aria-hidden /> Settings
            <DropdownMenuShortcut>⌘,</DropdownMenuShortcut>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </HotkeysPopover>
  );
}
