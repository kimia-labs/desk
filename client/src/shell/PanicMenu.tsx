import { create } from "zustand";
import { toast } from "sonner";
import { IconAlertOctagon } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { source, toErrorDto } from "@/data/source";
import { flattenEverything, isSellable } from "@/lib/flatten";
import { cancelAllOrders, closeAllPositions, plural } from "@/lib/tradeActions";
import { cancelTargets, stopVenueTwaps, twapsOf } from "@/lib/venueTwaps";
import type { OrderFrom } from "@/gen";
import type { Desk } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { useSession } from "@/store/session";
import { isStoppable, refreshSpotOrders } from "@/store/spotOrders";
import { activeLive, stopLiveStrategies, useStrategyRuns } from "@/store/strategyRuns";

// Cancel all / close all / flatten, shared by the navbar menu, Positions header, ⌘⇧X / ⌘⇧F and
// the daily loss limit. Each stops live strategies and algos first: one still running would
// trade again. Trailing stops and spot stop-losses go on, they only protect.

export type PanicKind = "cancel" | "close" | "flatten";

const perpPositions = (desk: Desk | null) => desk?.venues.flatMap((v) => v.positions).filter((p) => p.kind === "perp") ?? [];

async function reportFlatten(_: Desk | null, from: OrderFrom) {
  const left = await flattenEverything(from);
  if (left.length === 0) return void toast.success("Everything is closed. Spot tokens were not sold");
  toast.error("Not everything is closed", {
    duration: Infinity,
    description: (
      <ul className="flex flex-col gap-1">
        {left.map((line, i) => (
          <li key={i}>{line}</li>
        ))}
      </ul>
    ),
  });
}

const PANIC = {
  cancel: {
    label: "Cancel all orders",
    keys: "⌘⇧X",
    verb: "Cancel",
    noun: "open order",
    empty: "Nothing to cancel",
    description: "Every open order on every venue, TWAPs a venue runs, and waiting spot orders. TP/SL orders and stop-losses stay.",
    count: (desk: Desk | null) => cancelTargets(desk).count,
    run: (desk: Desk | null, from: OrderFrom) => cancelAllOrders(cancelTargets(desk).venues, undefined, from),
  },
  close: {
    label: "Close all positions",
    keys: "⌘⇧F",
    verb: "Close",
    noun: "position",
    empty: "Nothing to close",
    description: "Reduce-only market close of every perp position. Prediction positions stay.",
    count: (desk: Desk | null) => perpPositions(desk).length,
    run: (desk: Desk | null, from: OrderFrom) => closeAllPositions(perpPositions(desk), from),
  },
  flatten: {
    label: "Flatten everything",
    keys: "",
    verb: "Close",
    noun: "position",
    empty: "",
    description: "Cancels every open order, then closes all perps and pairs and sells open predictions at market. Spot tokens are not sold, except the ones a pair bought.",
    count: (desk: Desk | null) => (desk?.venues.flatMap((v) => v.positions).filter(isSellable) ?? []).length,
    run: reportFlatten,
  },
} satisfies Record<PanicKind, unknown>;

const PANIC_KINDS = Object.keys(PANIC) as PanicKind[];

/** kind outlives open so the dialog keeps its text while closing. */
const usePanic = create<{ kind: PanicKind; open: boolean; algos: number; spot: number; copies: number }>()(() => ({ kind: "cancel", open: false, algos: 0, spot: 0, copies: 0 }));

const liveCount = () => activeLive(useStrategyRuns.getState().runs).length;
const strategies = (n: number) => `${n} live ${n === 1 ? "strategy" : "strategies"}`;

/** From the menu click until the dialog is up. */
let isAsking = false;

async function algoCount() {
  const list = await source.algoList().catch(() => []);
  return list.filter((a) => (a.status === "running" || a.status === "paused") && a.spec.kind.type !== "trail").length;
}

/** Confirms with the count from desk state; nothing to do → toast, no dialog. */
export async function requestPanic(kind: PanicKind) {
  isAsking = true;
  const [ownAlgos, spot, copies] = await Promise.all([
    algoCount(),
    refreshSpotOrders().then((all) => all.filter(isStoppable).length, () => 0),
    source.copyList().then((s) => s.follows.filter((f) => f.on).length, () => 0),
  ]);
  // cancel counts the venues' own TWAPs with the orders
  const algos = ownAlgos + (kind === "cancel" ? 0 : twapsOf(useAccount.getState().desk).length);
  isAsking = false;
  const isIdle = PANIC[kind].count(useAccount.getState().desk) === 0 && liveCount() === 0 && algos === 0 && spot === 0 && copies === 0;
  // the screen can be behind the venue: flatten looks for itself
  if (isIdle && kind !== "flatten") return void toast.info(PANIC[kind].empty);
  usePanic.setState({ kind, open: true, algos, spot, copies });
}

const unlocked = () => useSession.getState().mode.mode !== "session" || useSession.getState().ensureUnlocked();

/** Stops what trades by itself, waits for its orders on their way, then acts. */
export async function runPanic(kind: PanicKind, from: OrderFrom = "panic") {
  // needs no key, so it comes before the unlock
  const sent = await source.autoStopAll().catch((e) => [`copy trading and spot orders not stopped: ${toErrorDto(e).message}`]);
  void refreshSpotOrders().catch(() => {});
  // even if stopping fails: the orders and positions still have to go
  await stopLiveStrategies();
  // algos sign the cancels of their own orders
  const isUnlocked = await unlocked();
  const left = [...sent, ...(await source.algoStopAll().catch((e) => [`algos not stopped: ${toErrorDto(e).message}`]))];
  if (left.length > 0) toast.warning(`Check these: ${left.join(", ")}`, { duration: Infinity });
  if (!isUnlocked) return void toast.error(`${PANIC[kind].label}: Desk is still locked, nothing was sent`, { duration: Infinity });
  // the desk after the stop: an order on its way may have filled
  const { desk } = useAccount.getState();
  // cancel and flatten take them with the orders
  const twaps = kind === "close" ? await stopVenueTwaps(desk) : [];
  if (twaps.length > 0) toast.error(`Can trade again after the close: ${twaps.join(", ")}`, { duration: Infinity });
  if (kind === "flatten" || PANIC[kind].count(desk) > 0) await PANIC[kind].run(desk, from);
  else if (left.length === 0) toast.success(`Stopped. ${PANIC[kind].empty}`);
}

const closePanic = (open: boolean) => !open && usePanic.setState({ open: false });

/** The menu would refocus its trigger after the dialog took focus. */
const keepDialogFocus = (e: Event) => {
  if (isAsking || usePanic.getState().open) e.preventDefault();
};

export function PanicDialog() {
  const kind = usePanic((s) => s.kind);
  const open = usePanic((s) => s.open);
  const count = useAccount((s) => PANIC[kind].count(s.desk));
  const action = PANIC[kind];
  const algos = usePanic((s) => s.algos);
  const spot = usePanic((s) => s.spot);
  const copies = usePanic((s) => s.copies);
  const live = useStrategyRuns((s) => activeLive(s.runs).length);
  const stops = [algos > 0 && plural(algos, "algo"), live > 0 && strategies(live), spot > 0 && plural(spot, "spot order"), copies > 0 && `copying ${plural(copies, "wallet")}`].filter(Boolean).join(" and ");
  const what = [stops && `stop ${stops}`, (count > 0 || !stops) && `${action.verb.toLowerCase()} ${plural(count, action.noun)}`].filter(Boolean).join(", then ");
  const isStopOnly = count === 0 && stops !== "" && kind !== "flatten";
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={closePanic}
      title={kind === "flatten" ? "Flatten everything?" : `${what[0].toUpperCase()}${what.slice(1)}?`}
      description={stops ? `First stops ${stops}. They don't restart. ${action.description}` : action.description}
      confirmLabel={isStopOnly ? "Stop them" : action.label}
      onConfirm={() => void runPanic(kind)}
      focusConfirm
    />
  );
}

/** Navbar menu; hidden unless the wallet can sign. The dialog stays mounted for the hotkeys. */
export function PanicMenu() {
  const isTradable = useAccount((s) => canTrade(s.wallet));
  return (
    <>
      {isTradable ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="destructive" aria-label="Panic: cancel all orders, close all positions or flatten everything" className="mx-1">
              <IconAlertOctagon aria-hidden /> Panic
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-max" onCloseAutoFocus={keepDialogFocus}>
            {PANIC_KINDS.map((kind) => (
              <DropdownMenuItem key={kind} variant="destructive" onSelect={() => void requestPanic(kind)}>
                {PANIC[kind].label}
                {PANIC[kind].keys && <DropdownMenuShortcut>{PANIC[kind].keys}</DropdownMenuShortcut>}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
      <PanicDialog />
    </>
  );
}
