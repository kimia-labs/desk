import { useEffect } from "react";
import { MotionConfig } from "motion/react";
import { WidgetFrame } from "@/board/WidgetFrame";
import { WidgetEmpty, WidgetError } from "@/board/WidgetStates";
import { DemoLabel } from "@/components/DemoLabel";
import { DeskToaster } from "@/components/DeskToaster";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useSubs } from "@/data/connect";
import { startPoll } from "@/lib/usePoll";
import { useSessionActivity } from "@/lib/useSessionActivity";
import { onFrame, say } from "@/lib/windows";
import { FundsDialog } from "@/overlays/FundsDialog";
import { SettingsModal } from "@/overlays/settings/SettingsModal";
import { SwitchWalletDialog } from "@/overlays/SwitchWalletDialog";
import { SensitiveConfirmDialog } from "@/overlays/touchId/SensitiveConfirmDialog";
import { UnlockDialog } from "@/overlays/touchId/UnlockDialog";
import { PanicDialog } from "@/shell/PanicMenu";
import { ServerDownBanner } from "@/shell/ServerDownBanner";
import { TradingHotkeyConfirm } from "@/shell/tradingHotkeys";
import { useDeskData } from "@/shell/useDeskData";
import { usePopoutShortcuts } from "@/shell/useShortcuts";
import { SOL_PRICE_SUBS, hasWallet, useAccount } from "@/store/account";
import { useBoards } from "@/store/boards";
import { refreshLossLimit } from "@/store/lossLimit";
import { usePairWatch } from "@/store/pairs";
import { useStrategyPolling } from "@/store/strategyRuns";
import { REGISTRY } from "@/widgets/registry";

const LOSS_LIMIT_POLL_MS = 5_000;

/**
 * One widget in its own window (`?widget=<id>`). Trades like the main window, with its own dialogs. What
 * watches in the background (alerts, algo reports, the loss limit's flatten, notices) runs in the main window only.
 */
export default function PopoutApp({ id }: { id: string }) {
  const { error, retry } = useDeskData();
  const widget = useBoards((s) => s.popped.find((p) => p.widget.id === id)?.widget);
  const walletEpoch = useAccount((s) => s.walletEpoch);
  const module = widget && REGISTRY[widget.type];

  usePopoutShortcuts();
  useSessionActivity();
  usePairWatch(false);
  useStrategyPolling();
  useSubs(useAccount((s) => hasWallet(s.wallet)) ? SOL_PRICE_SUBS : []);
  useEffect(() => startPoll(() => refreshLossLimit(), LOSS_LIMIT_POLL_MS), []);
  // both save the boards: before those are loaded that would save an empty desk over them
  const isLoaded = widget !== undefined;
  useEffect(() => {
    if (!isLoaded) return;
    // the trading hotkeys act on the widget in focus: here there is one
    useBoards.getState().focusWidget(id);
    return onFrame((frame) => useBoards.getState().setPoppedFrame(id, frame));
  }, [id, isLoaded]);
  useEffect(() => {
    // the app hears the close from Rust
    const onHide = () => "__TAURI_INTERNALS__" in window || say({ kind: "closed", id });
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }, [id]);
  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={300}>
        <div className="flex h-full flex-col bg-background p-1">
          <h1 className="sr-only">{module?.title ?? "Widget"}</h1>
          <div className="flex justify-end empty:hidden [&>*]:mb-1">
            <DemoLabel />
          </div>
          <ServerDownBanner />
          <div className="min-h-0 flex-1">
            {error !== undefined ? (
              <WidgetError message={`This window couldn't start: ${error}. Your open orders and positions are still on the venue.`} onRetry={retry} />
            ) : widget && module ? (
              <WidgetFrame key={walletEpoch} widget={widget} module={module} />
            ) : (
              <WidgetEmpty message="This widget is on the board. You can close this window." />
            )}
          </div>
        </div>
        <SettingsModal />
        <FundsDialog />
        <SwitchWalletDialog />
        <SensitiveConfirmDialog />
        <UnlockDialog />
        <TradingHotkeyConfirm />
        <PanicDialog />
        <DeskToaster />
      </TooltipProvider>
    </MotionConfig>
  );
}
