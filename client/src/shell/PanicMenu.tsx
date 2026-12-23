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
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { plural } from "@/lib/tradeActions";
import { cancelTargets, twapsOf } from "@/lib/venueTwaps";
import { WIDGET_ID } from "@/lib/windows";
import type { PanicKind } from "@/gen";
import type { Desk, Position } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { isStoppable, refreshSpotOrders } from "@/store/spotOrders";
import { activeLive, syncAuth, useStrategyRuns } from "@/store/strategyRuns";

// Cancel all / close all / flatten, shared by the navbar menu, Positions header and ⌘⇧X / ⌘⇧F. Each
// stops live strategies and algos first: one still running would trade again. Trailing stops and spot
// stop-losses go on, they only protect.

const DONE_MS = 6_000;

const perpPositions = (desk: Desk | null) => desk?.venues.flatMap((v) => v.positions).filter((p) => p.kind === "perp") ?? [];

/** A resolved win is claimed, not sold. */
const isSellable = (p: Position) => p.kind === "perp" || (p.kind === "prediction" && !p.claimable);

const PANIC = {
  cancel: {
    label: "Cancel all orders",
    keys: "⌘⇧X",
    verb: "Cancel",
    noun: "open order",
    empty: "Nothing to cancel",
    description: "Every open order on every venue, TWAPs a venue runs, and waiting spot orders. TP/SL orders and stop-losses stay.",
    count: (desk: Desk | null) => cancelTargets(desk).count,
  },
  close: {
    label: "Close all positions",
    keys: "⌘⇧F",
    verb: "Close",
    noun: "position",
    empty: "Nothing to close",
    description: "Reduce-only market close of every perp position. Prediction positions stay.",
    count: (desk: Desk | null) => perpPositions(desk).length,
  },
  flatten: {
    label: "Flatten everything",
    keys: "",
    verb: "Close",
    noun: "position",
    empty: "",
    description: "Cancels every open order, then closes all perps and pairs and sells open predictions at market. Spot tokens are not sold, except the ones a pair bought.",
    count: (desk: Desk | null) => (desk?.venues.flatMap((v) => v.positions).filter(isSellable) ?? []).length,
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

let lastAsk = "";

/** Rust needs the unlock or an approval for a Panic or the loss limit. It repeats the question in case this window reloaded. */
export const answerPanicAsks = () =>
  source.onPanicAsk(async ({ id, reason, orders }) => {
    if (id === lastAsk) return;
    lastAsk = id;
    await syncAuth().catch(() => {});
    const isOk = await authorize(reason, { orders: orders ?? undefined }).catch(() => false);
    await source.panicAnswer(id, isOk).catch((e) => console.error("panic answer not sent", e));
  });

const lines = (all: string[]) => (
  <ul className="flex flex-col gap-1">
    {all.map((line, i) => (
      <li key={i}>{line}</li>
    ))}
  </ul>
);

/** Rust does it (src-tauri/src/exits.rs), also when this window goes away; this shows how it went. */
export async function runPanic(kind: PanicKind) {
  const { label, empty } = PANIC[kind];
  const id = `panic-${kind}`;
  toast.loading(`${label}…`, { id, duration: Infinity, description: undefined });
  try {
    const { done, left, refused } = await source.panic(kind);
    const what = done.length > 0 ? `${label}: done` : `Stopped. ${empty}`;
    if (left.length === 0) toast.success(kind === "flatten" ? "Everything is closed. Spot tokens were not sold" : what, { id, duration: DONE_MS, description: done.length > 0 ? lines(done) : undefined });
    // the main window shows Rust's notice about it
    else if (refused || WIDGET_ID) toast.error(refused ? `${label}: nothing was sent` : `${label}: not everything is done`, { id, duration: Infinity, description: lines(left) });
    else toast.dismiss(id);
    if (done.length > 0 && kind !== "cancel") playFill();
  } catch (e) {
    toast.error(`${label}: ${toErrorDto(e).message}`, { id, duration: Infinity });
  }
  void refreshSpotOrders().catch(() => {});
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
