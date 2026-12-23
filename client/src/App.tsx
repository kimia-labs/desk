import { useCallback, useEffect, useState } from "react";
import { MotionConfig } from "motion/react";
import { DeskToaster } from "@/components/DeskToaster";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Board } from "@/board/Board";
import { WidgetError } from "@/board/WidgetStates";
import { seedFirstBoard } from "@/board/presets";
import { useBoards } from "@/store/boards";
import { usePairWatch } from "@/store/pairs";
import { useAccount } from "@/store/account";
import { useUi } from "@/store/ui";
import { TopNav } from "@/shell/TopNav";
import { useDeskData } from "@/shell/useDeskData";
import { usePopouts } from "@/shell/usePopouts";
import { useShortcuts } from "@/shell/useShortcuts";
import { Watchdogs } from "@/shell/Watchdogs";
import { TradingHotkeyConfirm } from "@/shell/tradingHotkeys";
import { CommandPalette } from "@/overlays/CommandPalette";
import { Onboarding } from "@/overlays/Onboarding";
import { SettingsModal } from "@/overlays/settings/SettingsModal";
import { SwitchWalletDialog } from "@/overlays/SwitchWalletDialog";
import { FundsDialog } from "@/overlays/FundsDialog";
import { SendDialog } from "@/overlays/SendDialog";
import { SensitiveConfirmDialog } from "@/overlays/touchId/SensitiveConfirmDialog";
import { GuideStrip } from "@/shell/GuideStrip";
import { MigrationBanner } from "@/shell/MigrationBanner";
import { ServerDownBanner } from "@/shell/ServerDownBanner";
import { UnlockDialog } from "@/overlays/touchId/UnlockDialog";
import { useSessionActivity } from "@/lib/useSessionActivity";
import { WidgetPalette } from "@/overlays/WidgetPalette";
import { PortfolioPage } from "@/pages/portfolio";

const showBoard = () => useUi.getState().set({ view: "board" });

export default function App() {
  const { isDataReady, error, retry } = useDeskData();
  const [closingBoardId, setClosingBoardId] = useState<string | null>(null);
  const closingBoard = useBoards((s) => s.boards.find((b) => b.id === closingBoardId));
  const requestCloseBoard = useCallback((id: string) => setClosingBoardId(id), []);
  useShortcuts(requestCloseBoard);
  useSessionActivity();
  usePairWatch();
  usePopouts();

  useEffect(() => {
    if (useBoards.persist.hasHydrated()) seedFirstBoard();
    return useBoards.persist.onFinishHydration(seedFirstBoard);
  }, []);

  // any board switch (tabs, ⌘1-9, ⌘K, new board) leaves the Portfolio page
  useEffect(() => useBoards.subscribe((s, prev) => void (s.activeBoardId !== prev.activeBoardId && showBoard())), []);

  const view = useUi((s) => s.view);
  const walletEpoch = useAccount((s) => s.walletEpoch);

  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={300}>
        <div className="flex h-full flex-col bg-background">
          <h1 className="sr-only">Desk</h1>
          {/* pl clears the macOS traffic lights (trafficLightPosition x=20) */}
          <div data-tauri-drag-region className="shrink-0 pr-4 pl-[100px]">
            <TopNav onCloseBoard={requestCloseBoard} />
          </div>
          <MigrationBanner />
          <ServerDownBanner />
          <GuideStrip />
          <div className="min-h-0 flex-1 px-2 pb-2">
            <div className="flex h-full min-w-0 flex-col overflow-hidden rounded-window bg-surface p-2">
              {error !== undefined ? (
                <WidgetError
                  message={`Desk couldn't start: ${error}. No prices or balances are shown. Your open orders and positions are still on the venue.`}
                  onRetry={retry}
                />
              ) : view === "portfolio" ? <PortfolioPage key={walletEpoch} onBack={showBoard} /> : <Board key={walletEpoch} />}
            </div>
          </div>
        </div>

        <CommandPalette />
        <WidgetPalette />
        <SettingsModal />
        <FundsDialog />
        <SendDialog />
        <SwitchWalletDialog />
        <Onboarding />
        <SensitiveConfirmDialog />
        <UnlockDialog />
        <TradingHotkeyConfirm />
        {isDataReady && <Watchdogs />}
        <DeskToaster />
        <ConfirmDialog
          open={!!closingBoard}
          onOpenChange={(open) => !open && setClosingBoardId(null)}
          title={`Close ${closingBoard?.name ?? "board"}?`}
          description="The board and its widget layout are deleted. Your account and other boards are not affected."
          confirmLabel="Close board"
          onConfirm={() => closingBoardId && useBoards.getState().deleteBoard(closingBoardId)}
        />
      </TooltipProvider>
    </MotionConfig>
  );
}
