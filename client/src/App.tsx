import { useCallback, useEffect, useState } from "react";
import { MotionConfig } from "motion/react";
import { toast } from "sonner";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { Board } from "@/board/Board";
import { createDefaultBoard } from "@/board/defaultBoard";
import { startData } from "@/data/connect";
import { toErrorDto, type DataSourceKind } from "@/data/source";
import { useBoards } from "@/store/boards";
import { useSettings } from "@/store/settings";
import { DeskSidebar } from "@/shell/Sidebar";
import { TopNav } from "@/shell/TopNav";
import { TabStrip } from "@/shell/TabStrip";
import { useShortcuts } from "@/shell/useShortcuts";
import { TradingHotkeyConfirm } from "@/shell/tradingHotkeys";
import { CommandPalette } from "@/overlays/CommandPalette";
import { Onboarding } from "@/overlays/Onboarding";
import { SettingsSheet } from "@/overlays/SettingsSheet";
import { TouchIdDialog } from "@/overlays/TouchIdDialog";
import { WidgetPalette } from "@/overlays/WidgetPalette";

/** First run: give the user an editable copy of the Default board. */
function seedDefaultBoard() {
  const { boards, addBoard } = useBoards.getState();
  if (boards.length === 0) addBoard(createDefaultBoard());
}

export default function App() {
  const [closingBoardId, setClosingBoardId] = useState<string | null>(null);
  const closingBoard = useBoards((s) => s.boards.find((b) => b.id === closingBoardId));
  const requestCloseBoard = useCallback((id: string) => setClosingBoardId(id), []);
  useShortcuts(requestCloseBoard);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let alive = true;
    let started = false;
    // once per run: hasHydrated() and onFinishHydration can both fire
    const start = () => {
      if (started) return;
      started = true;
      const boot = (kind: DataSourceKind): Promise<void> =>
        startData(kind).then((s) => void (alive ? (stop = s) : s()));
      void boot(useSettings.getState().dataSource).catch((e) => {
        toast.error(`Data source failed: ${toErrorDto(e).message}`);
        // Rust needs the desktop app; in a plain browser fall back to mock
        if (useSettings.getState().dataSource !== "rust") return;
        useSettings.getState().set({ dataSource: "mock" });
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

  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={300}>
        <div className="flex h-full flex-col bg-background">
          <h1 className="sr-only">Desk</h1>
          {/* pl clears the macOS traffic lights (trafficLightPosition x=20) */}
          <div data-tauri-drag-region className="shrink-0 pr-4 pl-[100px]">
            <TopNav />
          </div>
          <div className="min-h-0 flex-1 px-2 pb-2">
            <div className="flex h-full overflow-hidden rounded-window bg-surface">
              <DeskSidebar />
              <div className="flex min-w-0 flex-1 flex-col gap-3 px-4 py-4">
                <TabStrip onCloseBoard={requestCloseBoard} />
                <Board />
              </div>
            </div>
          </div>
        </div>

        <CommandPalette />
        <WidgetPalette />
        <SettingsSheet />
        <Onboarding />
        <TouchIdDialog />
        <TradingHotkeyConfirm />
        <Toaster position="bottom-right" duration={4000} />
        <ConfirmDialog
          open={!!closingBoard}
          onOpenChange={(open) => !open && setClosingBoardId(null)}
          title={`Close ${closingBoard?.name ?? "board"}?`}
          description="The board and its widget layout are deleted. Your sidebar and account are not affected."
          confirmLabel="Close board"
          onConfirm={() => closingBoardId && useBoards.getState().deleteBoard(closingBoardId)}
        />
      </TooltipProvider>
    </MotionConfig>
  );
}
