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
import { cancelAllOrders, closeAllPositions, isCancellable, plural } from "@/lib/tradeActions";
import type { Desk } from "@/model";
import { canTrade, useAccount } from "@/store/account";

// Cancel all / close all, shared by the navbar menu, Positions header and ⌘⇧X / ⌘⇧F.

export type PanicKind = "cancel" | "close";

const cancellableOrders = (desk: Desk | null) => desk?.venues.flatMap((v) => v.openOrders).filter(isCancellable) ?? [];
const perpPositions = (desk: Desk | null) => desk?.venues.flatMap((v) => v.positions).filter((p) => p.kind === "perp") ?? [];

const PANIC = {
  cancel: {
    label: "Cancel all orders",
    keys: "⌘⇧X",
    verb: "Cancel",
    noun: "open order",
    empty: "Nothing to cancel",
    description: "Every open order on every venue. TP/SL orders stay.",
    count: (desk: Desk | null) => cancellableOrders(desk).length,
    run: (desk: Desk | null) => cancelAllOrders([...new Set(cancellableOrders(desk).map((o) => o.venue))]),
  },
  close: {
    label: "Close all positions",
    keys: "⌘⇧F",
    verb: "Close",
    noun: "position",
    empty: "Nothing to close",
    description: "Reduce-only market close of every perp position. Prediction positions stay.",
    count: (desk: Desk | null) => perpPositions(desk).length,
    run: (desk: Desk | null) => closeAllPositions(perpPositions(desk)),
  },
} satisfies Record<PanicKind, unknown>;

const PANIC_KINDS = Object.keys(PANIC) as PanicKind[];

/** kind outlives open so the dialog keeps its text while closing. */
const usePanic = create<{ kind: PanicKind; open: boolean }>()(() => ({ kind: "cancel", open: false }));

/** Confirms with the count from desk state; nothing to do → toast, no dialog. */
export function requestPanic(kind: PanicKind) {
  if (PANIC[kind].count(useAccount.getState().desk) === 0) return void toast.info(PANIC[kind].empty);
  usePanic.setState({ kind, open: true });
}

const closePanic = (open: boolean) => !open && usePanic.setState({ open: false });

/** The menu would refocus its trigger after the dialog took focus. */
const keepDialogFocus = (e: Event) => {
  if (usePanic.getState().open) e.preventDefault();
};

function PanicDialog() {
  const kind = usePanic((s) => s.kind);
  const open = usePanic((s) => s.open);
  const count = useAccount((s) => PANIC[kind].count(s.desk));
  const action = PANIC[kind];
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={closePanic}
      title={`${action.verb} ${plural(count, action.noun)}?`}
      description={action.description}
      confirmLabel={action.label}
      onConfirm={() => void action.run(useAccount.getState().desk)}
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
            <Button variant="ghost" size="icon" aria-label="Panic: cancel all orders or close all positions" className="text-muted-foreground">
              <IconAlertOctagon aria-hidden />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" onCloseAutoFocus={keepDialogFocus}>
            {PANIC_KINDS.map((kind) => (
              <DropdownMenuItem key={kind} variant="destructive" onSelect={() => requestPanic(kind)}>
                {PANIC[kind].label}
                <DropdownMenuShortcut>{PANIC[kind].keys}</DropdownMenuShortcut>
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
      <PanicDialog />
    </>
  );
}
