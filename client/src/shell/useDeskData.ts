import { useEffect, useState } from "react";
import { startData } from "@/data/connect";
import { toErrorDto } from "@/data/source";
import { startChosen } from "@/lib/boot";
import { startWindowSync } from "@/lib/windowSync";
import { answerPanicAsks } from "@/shell/PanicMenu";
import { attachSession } from "@/store/session";
import { useSettings } from "@/store/settings";

/** Boots a window: prices and account from the chosen source, the lock state, and the other windows' changes. */
export function useDeskData() {
  const [isDataReady, setDataReady] = useState(false);
  const [boot, setBoot] = useState<{ attempt: number; error?: string }>({ attempt: 0 });

  useEffect(startWindowSync, []);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let alive = true;
    let started = false;
    // once per run: hasHydrated() and onFinishHydration can both fire
    const start = () => {
      if (started) return;
      started = true;
      const { dataSource, serverUrl } = useSettings.getState();
      startChosen(dataSource, (kind) =>
        startData(kind, serverUrl).then((stopData) => {
          const detachSession = attachSession();
          const stopAnswering = answerPanicAsks();
          const stopAll = () => {
            detachSession();
            stopAnswering();
            stopData();
          };
          if (!alive) return stopAll();
          stop = stopAll;
          setDataReady(true);
        }),
      ).catch((e) => alive && setBoot((b) => ({ ...b, error: toErrorDto(e).message })));
    };
    // dataSource is persisted (async in Tauri): read it only after hydration
    if (useSettings.persist.hasHydrated()) start();
    const off = useSettings.persist.onFinishHydration(start);
    return () => {
      alive = false;
      off();
      stop?.();
    };
  }, [boot.attempt]);

  const compact = useSettings((s) => s.compact);
  const colorblind = useSettings((s) => s.colorblind);
  useEffect(() => {
    const root = document.documentElement.dataset;
    root.density = compact ? "compact" : "comfortable";
    root.palette = colorblind ? "cb" : "default";
  }, [compact, colorblind]);

  return { isDataReady, error: boot.error, retry: () => setBoot((b) => ({ attempt: b.attempt + 1 })) };
}
