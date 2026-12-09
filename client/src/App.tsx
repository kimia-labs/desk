import { useCallback, useEffect, useState } from "react";
import { MotionConfig } from "motion/react";
import { toast } from "sonner";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Board } from "@/board/Board";
import { createDefaultBoard } from "@/board/defaultBoard";
import { startData } from "@/data/connect";
import { attachSession } from "@/store/session";
import { toErrorDto, type DataSourceKind } from "@/data/source";
import { useBoards } from "@/store/boards";
import { usePairWatch } from "@/store/pairs";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { TopNav } from "@/shell/TopNav";
import { useShortcuts } from "@/shell/useShortcuts";
import { TradingHotkeyConfirm } from "@/shell/tradingHotkeys";
import { CommandPalette } from "@/overlays/CommandPalette";
import { Onboarding } from "@/overlays/Onboarding";
import { SettingsModal } from "@/overlays/settings/SettingsModal";
import { FundsDialog } from "@/overlays/FundsDialog";
import { SensitiveConfirmDialog } from "@/overlays/touchId/SensitiveConfirmDialog";
import { MigrationBanner } from "@/shell/MigrationBanner";
import { UnlockDialog } from "@/overlays/touchId/UnlockDialog";
import { useSessionActivity } from "@/lib/useSessionActivity";
import { WidgetPalette } from "@/overlays/WidgetPalette";
import { PortfolioPage } from "@/pages/portfolio";

/** First run: give the user an editable copy of the Default board. */
function seedDefaultBoard() {
  const { boards, addBoard } = useBoards.getState();
  if (boards.length === 0) addBoard(createDefaultBoard());
}

const showBoard = () => useUi.getState().set({ view: "board" });

export default function App() {
  const [closingBoardId, setClosingBoardId] = useState<string | null>(null);
  const closingBoard = useBoards((s) => s.boards.find((b) => b.id === closingBoardId));
  const requestCloseBoard = useCallback((id: string) => setClosingBoardId(id), []);
  useShortcuts(requestCloseBoard);
  useSessionActivity();
  usePairWatch();

  useEffect(() => {
    let stop: (() => void) | undefined;
    let alive = true;
    let started = false;
    // once per run: hasHydrated() and onFinishHydration can both fire
    const start = () => {
      if (started) return;
      started = true;
      const boot = (kind: DataSourceKind): Promise<void> =>
        startData(kind, useSettings.getState().serverUrl).then((stopData) => {
          const detachSession = attachSession();
          const stopAll = () => {
            detachSession();
            stopData();
          };
          if (alive) stop = stopAll;
          else stopAll();
        });
      void boot(useSettings.getState().dataSource).catch((e) => {
        toast.error(`Data source failed: ${toErrorDto(e).message}`);
        // Server / Rust unreachable: fall back to mock for this session only (not saved, so the
        // next launch tries the chosen source again)
        if (useSettings.getState().dataSource === "mock") return;
        return boot("mock");
      });
    };
    // dataSource is persisted (async in Tauri): read it only after hydration
    if (useSettings.persist.hasHydrated()) start();
    const off = useSettings.persist.onFinishHydration(start);
    return () => {
      alive = false;
      off();
      stop?.();
    };
  }, []);

  const compact = useSettings((s) => s.compact);
  const colorblind = useSettings((s) => s.colorblind);
  useEffect(() => {
    const root = document.documentElement.dataset;
    root.density = compact ? "compact" : "comfortable";
    root.palette = colorblind ? "cb" : "default";
  }, [compact, colorblind]);

  useEffect(() => {
    if (useBoards.persist.hasHydrated()) seedDefaultBoard();
    return useBoards.persist.onFinishHydration(seedDefaultBoard);
  }, []);

  // any board switch (tabs, ⌘1-9, ⌘K, new board) leaves the Portfolio page
  useEffect(() => useBoards.subscribe((s, prev) => void (s.activeBoardId !== prev.activeBoardId && showBoard())), []);

  const view = useUi((s) => s.view);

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
          <div className="min-h-0 flex-1 px-2 pb-2">
            <div className="flex h-full min-w-0 flex-col overflow-hidden rounded-window bg-surface p-2">
              {view === "portfolio" ? <PortfolioPage onBack={showBoard} /> : <Board />}
            </div>
          </div>
        </div>

        <CommandPalette />
        <WidgetPalette />
        <SettingsModal />
        <FundsDialog />
        <Onboarding />
        <SensitiveConfirmDialog />
        <UnlockDialog />
        <TradingHotkeyConfirm />
        <Toaster position="bottom-right" duration={4000} />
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
