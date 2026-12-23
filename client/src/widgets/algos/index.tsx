import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { WalletGate, WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import type { AlgoState, AlgoStatus } from "@/gen";
import { formatNumber } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { cn } from "@/lib/utils";
import { VENUE_LABEL } from "@/model";
import { useAccount } from "@/store/account";
import type { WidgetModule } from "@/widgets/types";
import { VenueTwapRow } from "./VenueTwaps";
import { twapsOf } from "@/lib/venueTwaps";
import { algoName, algoProgress, isActive, sortAlgos, stopGuard } from "./algoView";

// ponytail: polls algo_list; switch to the {type:"algo"} stream event once connect.ts routes it
const POLL_MS = 1_000;
const PRICE_DECIMALS = 4;

const STATUS_TONE: Record<AlgoStatus, string> = {
  running: "text-pos",
  paused: "text-warn",
  done: "text-muted-foreground",
  cancelled: "text-muted-foreground",
  failed: "text-neg",
};

export function useAlgoList() {
  const [list, setList] = useState<AlgoState[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const refresh = useCallback(async () => {
    try {
      setList(sortAlgos(await source.algoList()));
      setError(null);
    } catch (e) {
      setError(toErrorDto(e).message);
    }
  }, []);
  useEffect(() => {
    void refresh();
    const timer = setInterval(refresh, POLL_MS);
    return () => clearInterval(timer);
  }, [refresh]);
  return { list, error, refresh };
}

const Algos = () => <AlgoList {...useAlgoList()} />;

/** Every algo with its Pause / Resume / Cancel; also the Algos tab of Positions. */
export function AlgoList({ list, error, refresh }: ReturnType<typeof useAlgoList>) {
  const twaps = twapsOf(useAccount((s) => s.desk));
  if (error && !list && twaps.length === 0) return <WidgetError message={`Couldn't load algos: ${error}`} onRetry={refresh} />;
  if (!list && twaps.length === 0) return <WidgetLoading rows={3} />;
  if (!list?.length && twaps.length === 0) return <WidgetEmpty message="No algos yet. Start TWAP, Chase, Swarm or Scale Side from the order ticket, or a trailing stop from a position's menu." />;
  return (
    <ul className="flex h-full flex-col gap-2 overflow-auto p-3 text-[12px]">
      {twaps.map((t) => (
        <VenueTwapRow key={`${t.venue}:${t.id}`} twap={t} />
      ))}
      {error ? <li className="text-neg">Couldn't load Desk's algos: {error}</li> : null}
      {list?.some((a) => a.status === "running") ? (
        <li className="text-[11px] text-muted-foreground">Your Mac stays awake while an algo runs, but algos wait when the lid closes, the screen turns off or Desk locks.</li>
      ) : null}
      {list?.map((a) => (
        <AlgoRow key={a.id} algo={a} onChanged={refresh} />
      ))}
    </ul>
  );
}

function AlgoRow({ algo, onChanged }: { algo: AlgoState; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);
  const label = algoName(algo.spec);
  const isTrail = algo.spec.kind.type === "trail";
  const progress = algoProgress(algo);
  const desk = useAccount((s) => s.desk);
  const guard = isActive(algo) || algo.status === "failed" ? stopGuard(algo, desk) : null;

  async function act(verb: string, run: () => Promise<unknown>) {
    setBusy(true);
    try {
      await run();
    } catch (e) {
      toast.error(`${verb} failed: ${toErrorDto(e).message}`);
    } finally {
      setBusy(false);
      onChanged();
    }
  }
  const resume = () =>
    act("Resume", async () => {
      if (await authorize(`Resume ${label}`)) await source.algoResume(algo.id);
    });

  return (
    <li className="flex flex-col gap-1.5 rounded-control bg-background/40 p-3">
      <div className="flex items-baseline justify-between gap-2">
        <span className="min-w-0 truncate font-semibold">{label}</span>
        <span className={cn("shrink-0 capitalize", STATUS_TONE[algo.status])}>{algo.status}</span>
      </div>
      {isTrail ? null : (
        <>
          <div
            role="progressbar"
            aria-label={`${label} filled`}
            aria-valuenow={Math.round(progress)}
            aria-valuemin={0}
            aria-valuemax={100}
            className="h-1.5 overflow-hidden rounded-full bg-panel-2"
          >
            <div className={cn("h-full", algo.spec.side === "buy" ? "bg-pos" : "bg-neg")} style={{ width: `${progress}%` }} />
          </div>
          <div className="flex flex-wrap justify-between gap-x-3 tabular-nums text-[11px] text-muted-foreground">
            <span>
              {formatNumber(Number(algo.filled), PRICE_DECIMALS)} / {algo.spec.size}
            </span>
            <span>avg {algo.avgPrice ? formatNumber(algo.avgPrice, PRICE_DECIMALS) : "—"}</span>
            <span>{algo.childOrders} orders</span>
            <span>{VENUE_LABEL[algo.spec.venue]}</span>
          </div>
        </>
      )}
      {algo.message ? <p className="text-[11px] text-muted-foreground">{algo.message}</p> : null}
      {guard && (isTrail || algo.status !== "running") ? <p className={cn("text-[11px]", guard.isSafe ? "text-muted-foreground" : "text-warn")}>{guard.text}</p> : null}
      {isActive(algo) ? (
        <div className="flex justify-end gap-1.5">
          {algo.status === "running" ? (
            <Button size="xs" variant="secondary" disabled={busy} onClick={() => act("Pause", () => source.algoPause(algo.id))}>
              Pause
            </Button>
          ) : (
            <Button size="xs" variant="secondary" disabled={busy} onClick={resume}>
              Resume
            </Button>
          )}
          <Button size="xs" variant="secondary" disabled={busy} onClick={() => act("Cancel", () => source.algoCancel(algo.id))}>
            Cancel
          </Button>
        </div>
      ) : null}
    </li>
  );
}

const algos: WidgetModule<Record<string, never>> = {
  type: "algos",
  title: "Algos",
  group: "Place trades",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 4, h: 8 },
  minSize: { w: 3, h: 4 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Running, paused and finished algo orders. They stop when the app closes and come back paused; a trailing stop's last stop-loss stays on the venue.</p>,
  View: () => (
    <WalletGate action="see your algos">
      <Algos />
    </WalletGate>
  ),
};

export default algos;
