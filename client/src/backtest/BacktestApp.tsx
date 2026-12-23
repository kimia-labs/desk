import { useEffect, useState } from "react";
import { MotionConfig } from "motion/react";
import { DemoLabel } from "@/components/DemoLabel";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { initSource, toErrorDto } from "@/data/source";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { attachSession } from "@/store/session";
import { UnlockDialog } from "@/overlays/touchId/UnlockDialog";
import type { Venue } from "@/model";
import { EditorPane } from "./editor/EditorPane";
import { ResultsPane } from "./results/ResultsPane";
import { loadAll, run, save, useBacktest } from "./useBacktest";

// The Backtest window (`?window=backtest`): strategy editor left, results right. Shares the main
// window's data source; needs only the perp market list (no streams).

const PERP_VENUES: Venue[] = ["pacifica", "phoenix"];

export default function BacktestApp() {
  const [boot, setBoot] = useState<{ error?: string; attempt: number; ready: boolean }>({ attempt: 0, ready: false });
  const strategies = useBacktest((s) => s.strategies);

  useEffect(() => {
    let alive = true;
    let started = false;
    let detachSession = () => {};
    const start = async () => {
      await hydrated(useBacktest);
      const { dataSource, serverUrl } = useSettings.getState();
      const src = await initSource(dataSource, serverUrl);
      const markets = (await Promise.all(PERP_VENUES.map((v) => src.markets(v).catch(() => [])))).flat().filter((m) => m.kind === "perp");
      useMarket.setState({ markets });
      // first open: trade BTC (else the first perp)
      const { form } = useBacktest.getState();
      const btc = markets.find((m) => m.symbol === "BTC") ?? markets[0];
      if (!form.markets.length && btc) useBacktest.setState({ form: { ...form, markets: [btc.id] } });
      await loadAll();
      // going live unlocks like a trade in the main window
      if (alive) detachSession = attachSession();
    };
    // once per attempt: hasHydrated() and onFinishHydration can both fire
    const go = () => {
      if (started) return;
      started = true;
      void start().then(
        () => alive && setBoot((b) => ({ ...b, ready: true, error: undefined })),
        (e) => alive && setBoot((b) => ({ ...b, error: toErrorDto(e).message })),
      );
    };
    // dataSource is persisted (async in Tauri): read it only after hydration
    if (useSettings.persist.hasHydrated()) go();
    const off = useSettings.persist.onFinishHydration(go);
    return () => {
      alive = false;
      off();
      detachSession();
    };
  }, [boot.attempt]);

  useWindowChrome();

  return (
    <MotionConfig reducedMotion="user">
      <TooltipProvider delayDuration={300}>
        <div className="flex h-full flex-col bg-background p-2">
          <h1 className="sr-only">Backtest</h1>
          <div className="flex justify-end empty:hidden [&>*]:mb-1">
            <DemoLabel />
          </div>
          {boot.error ? (
            <WidgetError message={`Backtests unavailable: ${boot.error}`} onRetry={() => setBoot((b) => ({ ...b, attempt: b.attempt + 1, error: undefined }))} />
          ) : !boot.ready || strategies === null ? (
            <WidgetLoading rows={10} />
          ) : (
            <div className="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_clamp(420px,45%,560px)] gap-2">
              <EditorPane />
              <ResultsPane />
            </div>
          )}
        </div>
        <UnlockDialog />
        <Toaster />
      </TooltipProvider>
    </MotionConfig>
  );
}

type Persisted = { persist: { hasHydrated: () => boolean; onFinishHydration: (fn: () => void) => () => void } };
const hydrated = (store: Persisted) =>
  new Promise<void>((resolve) => {
    if (store.persist.hasHydrated()) return resolve();
    const off = store.persist.onFinishHydration(() => (off(), resolve()));
  });

/** Density/palette like the main window, and the window's shortcuts: ⌘S save, ⌘↵ run. */
function useWindowChrome() {
  const compact = useSettings((s) => s.compact);
  const colorblind = useSettings((s) => s.colorblind);
  useEffect(() => {
    const root = document.documentElement.dataset;
    root.density = compact ? "compact" : "comfortable";
    root.palette = colorblind ? "cb" : "default";
  }, [compact, colorblind]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      if (e.key === "s") {
        e.preventDefault();
        void save();
      } else if (e.key === "Enter") {
        e.preventDefault();
        void run();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
