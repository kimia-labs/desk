import {
  IconEye,
  IconEyeOff,
  IconFlask,
  IconPlus,
  IconPointer,
  IconSettings,
  IconVolume,
  IconVolumeOff,
  type Icon,
} from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useSettings } from "@/store/settings";
import { openSettings, useUi } from "@/store/ui";
import { AccountMenu } from "@/shell/AccountMenu";
import { BoardTabs } from "@/shell/BoardTabs";
import { HotkeysPopover } from "@/shell/HotkeysPopover";
import { NavBalance } from "@/shell/NavBalance";
import { NavTip } from "@/shell/NavTip";
import { PanicMenu } from "@/shell/PanicMenu";
import { SessionChip } from "@/shell/SessionChip";
import { FOCUS_RING } from "@/shell/navClasses";
import { openBacktestWindow } from "@/backtest/openWindow";
import kimiaMark from "@/assets/brand/kimia-mark.png";

const ICON_BTN = "text-muted-foreground";
const ICON_BTN_ON = "skeuo bg-panel text-foreground";
/** HotkeysPopover renders its own trigger; match the ghost icon buttons around it. */
const HOTKEYS_TRIGGER = cn(
  "flex size-8 items-center justify-center rounded-lg text-muted-foreground transition-colors duration-150 hover:bg-panel hover:text-foreground",
  FOCUS_RING,
);

const toggleDesigner = () => useUi.getState().set({ designerMode: !useUi.getState().designerMode });
const toggleHideBalances = () => useSettings.getState().set({ hideBalances: !useSettings.getState().hideBalances });
const toggleFillSound = () => useSettings.getState().set({ fillSound: !useSettings.getState().fillSound });
const toggleWidgetPalette = () => useUi.getState().set({ widgetPaletteOpen: !useUi.getState().widgetPaletteOpen });

export function TopNav({ onCloseBoard }: { onCloseBoard: (id: string) => void }) {
  const isDesigner = useUi((s) => s.designerMode);
  const isHidden = useSettings((s) => s.hideBalances);
  const isSoundOn = useSettings((s) => s.fillSound);
  const isPaletteOpen = useUi((s) => s.widgetPaletteOpen);

  return (
    <div data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-3">
      <img src={kimiaMark} alt="Desk" width={20} height={20} className="h-5 w-5 shrink-0" />
      <BoardTabs onCloseBoard={onCloseBoard} />

      <div className="ml-auto flex shrink-0 items-center gap-1">
        <NavBalance />
        <SessionChip />
        <PanicMenu />
        <HotkeysPopover className={HOTKEYS_TRIGGER} />
        <NavToggle
          icon={IconPointer}
          label="Designer mode: draw orders on the chart"
          isOn={isDesigner}
          onToggle={toggleDesigner}
        />
        <NavToggle
          icon={isHidden ? IconEyeOff : IconEye}
          label={isHidden ? "Show balances" : "Hide balances"}
          isOn={isHidden}
          onToggle={toggleHideBalances}
        />
        <NavToggle
          icon={isSoundOn ? IconVolume : IconVolumeOff}
          label={isSoundOn ? "Mute fill sound" : "Unmute fill sound"}
          isOn={isSoundOn}
          onToggle={toggleFillSound}
        />
        <NavTip label="Backtest">
          <Button variant="ghost" size="icon" aria-label="Backtest" onClick={openBacktestWindow} className={ICON_BTN}>
            <IconFlask aria-hidden />
          </Button>
        </NavTip>
        <NavTip label="Settings" keys="⌘,">
          <Button variant="ghost" size="icon" aria-label="Settings" onClick={() => openSettings()} className={ICON_BTN}>
            <IconSettings aria-hidden />
          </Button>
        </NavTip>
        <NavTip label="Add widget">
          <Button variant="ghost" size="icon" aria-label="Add widget"
            aria-expanded={isPaletteOpen}
            onClick={toggleWidgetPalette}
            className={ICON_BTN}
          >
            <IconPlus aria-hidden />
          </Button>
        </NavTip>
        <AccountMenu />
      </div>
    </div>
  );
}

type ToggleProps = { icon: Icon; label: string; isOn: boolean; onToggle: () => void };

function NavToggle({ icon: ToggleIcon, label, isOn, onToggle }: ToggleProps) {
  return (
    <NavTip label={label}>
      <Button
        variant="ghost"
        size="icon"
        aria-label={label}
        aria-pressed={isOn}
        onClick={onToggle}
        className={cn(ICON_BTN, isOn && ICON_BTN_ON)}
      >
        <ToggleIcon aria-hidden />
      </Button>
    </NavTip>
  );
}
