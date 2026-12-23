import { IconPlus, IconPointer } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useUi } from "@/store/ui";
import { DemoLabel } from "@/components/DemoLabel";
import { AccountMenu } from "@/shell/AccountMenu";
import { BoardTabs } from "@/shell/BoardTabs";
import { LossChip } from "@/shell/LossChip";
import { MoreMenu } from "@/shell/MoreMenu";
import { NavBalance } from "@/shell/NavBalance";
import { NavTip } from "@/shell/NavTip";
import { PanicMenu } from "@/shell/PanicMenu";
import { SessionChip } from "@/shell/SessionChip";
import { StrategyChip } from "@/shell/StrategyChip";
import kimiaMark from "@/assets/brand/kimia-mark.png";

const NAV_BTN = "text-muted-foreground";
const NAV_BTN_ON = "skeuo bg-seg text-foreground";
const DESIGNER_LABEL = "Designer mode: draw orders on the chart";

const toggleDesigner = () => useUi.getState().set({ designerMode: !useUi.getState().designerMode });
const toggleWidgetPalette = () => useUi.getState().set({ widgetPaletteOpen: !useUi.getState().widgetPaletteOpen });

export function TopNav({ onCloseBoard }: { onCloseBoard: (id: string) => void }) {
  const isDesigner = useUi((s) => s.designerMode);
  const isPaletteOpen = useUi((s) => s.widgetPaletteOpen);

  return (
    <div data-tauri-drag-region className="flex h-14 shrink-0 items-center gap-3">
      <img src={kimiaMark} alt="Desk" width={20} height={20} className="h-5 w-5 shrink-0" />
      <BoardTabs onCloseBoard={onCloseBoard} />

      <div className="ml-auto flex shrink-0 items-center gap-1">
        <DemoLabel />
        <NavBalance />
        <SessionChip />
        <LossChip />
        <StrategyChip />
        <PanicMenu />
        <NavTip label={DESIGNER_LABEL}>
          <Button
            variant="ghost"
            aria-label={DESIGNER_LABEL}
            aria-pressed={isDesigner}
            onClick={toggleDesigner}
            className={cn(NAV_BTN, isDesigner && NAV_BTN_ON)}
          >
            <IconPointer aria-hidden /> Draw
          </Button>
        </NavTip>
        <NavTip label="Add widget">
          <Button variant="ghost" aria-label="Add widget" aria-expanded={isPaletteOpen} onClick={toggleWidgetPalette} className={NAV_BTN}>
            <IconPlus aria-hidden /> Widget
          </Button>
        </NavTip>
        <MoreMenu />
        <AccountMenu />
      </div>
    </div>
  );
}
