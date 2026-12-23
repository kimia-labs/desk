import { useCallback, useMemo, useState, type RefObject } from "react";
import type { Vela } from "@luxalgo/vela";
import { toast } from "sonner";
import { RemoveStopDialog } from "@/components/RemoveStopDialog";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { useAsk } from "@/components/useAsk";
import { source, toErrorDto } from "@/data/source";
import { describeMove, guardFor, moveBlock, moveNote, moveOrder } from "@/lib/moveOrder";
import { approved } from "@/lib/tradeActions";
import { decimal } from "@/lib/trading";
import type { Market, TpSl } from "@/model";
import { useAccount } from "@/store/account";
import { marketById } from "@/store/market";
import { exitNote } from "@/widgets/positions/TpslCell";
import {
  LEG_TAG,
  formatFor,
  orderLines,
  priceDecimals,
  pruneMoved,
  snapToTick,
  type Format,
  type LineAction,
  type Moved,
} from "./orderLines";
import { PointMenu, type Point } from "./PointMenu";
import { useTradeZones, withPnl } from "./tradeZones";
import { useChartLines } from "./useChartLines";

// C4: the desk's positions and orders for the chart's perp market as lines. Drag TP/SL → moved
// at once (reverts on error); drag a limit → the order moves (lib/moveOrder); a far-off price or a stop asks first; click → Cancel menu.

type Props = { chart: Vela | null; market: Market; merged: boolean; zones: boolean; pointer: RefObject<Point> };
type TpslAction = Extract<LineAction, { kind: "tpsl" }>;
type LineMenu = { at: Point; label: string; action: LineAction };

export function ChartOrders({ chart, market, merged, zones, pointer }: Props) {
  const desk = useAccount((s) => s.desk);
  const [moved, setMoved] = useState<Moved>({});
  const { ask, dialog } = useAsk();
  const [menu, setMenu] = useState<LineMenu | null>(null);
  const [stopRemoval, setStopRemoval] = useState<LineMenu | null>(null);

  const scope = useMemo(() => ({ market, merged }), [market, merged]);
  const format = useMemo(() => formatFor(scope), [scope]);
  const lines = useMemo(() => {
    const plain = orderLines(desk, scope, moved);
    return zones ? withPnl(plain) : plain;
  }, [desk, scope, moved, zones]);
  const liveMoves = pruneMoved(moved, lines);
  if (liveMoves !== moved) setMoved(liveMoves);

  const unmove = useCallback((id: string) => setMoved((m) => withoutKey(m, id)), []);

  const onMove = useCallback(
    (id: string, dropped: number) => {
      const action = lines.find((l) => l.id === id)?.action;
      if (!action) return;
      // a merged chart shows orders of other venues: their own tick counts
      const own = action.kind === "tpsl" ? action.position : action.order;
      const sizing = marketById(`${own.venue}:${own.symbol}`) ?? market;
      const to = snapToTick(dropped, sizing);
      if (to === action.deskPrice) return unmove(id);
      const revert = () => unmove(id);
      const show = () => setMoved((m) => ({ ...m, [id]: { from: action.deskPrice, to } }));
      if (action.kind === "tpsl") {
        show();
        const tpsl = movedTpsl(action, to, sizing);
        const note = exitNote(action.position, { [action.leg]: tpsl });
        return ask(note, { title: `Move ${LEG_TAG[action.leg]}`, confirmLabel: "Move", run: () => void moveTpsl(action, tpsl, to, format, revert), onNo: revert });
      }
      const { order } = action;
      const change = { price: to };
      const guard = guardFor(order);
      const blocked = moveBlock(order, change, sizing, guard.quote);
      if (blocked) {
        revert();
        return void toast.error(`Order not moved: ${blocked}.`);
      }
      show();
      const run = () => void moveOrder(order, change, sizing, "chart").then((isGone) => isGone || revert());
      ask(moveNote(order, change, guard), { title: `${describeMove(order, change, sizing)}?`, confirmLabel: "Move", run, onNo: revert });
    },
    [lines, market, format, unmove, ask],
  );

  const onClick = useCallback(
    (id: string) => {
      const line = lines.find((l) => l.id === id);
      if (line?.action && cancellable(line.action)) setMenu({ at: { ...pointer.current }, label: line.label, action: line.action });
    },
    [lines, pointer],
  );

  useChartLines(chart, lines, onMove, onClick);
  useTradeZones(chart, zones, lines);

  const cancelFromMenu = (m: LineMenu) => {
    if (m.action.kind === "tpsl" && m.action.leg === "stopLoss") setStopRemoval(m);
    else void cancelLine(m.action, m.label);
  };

  return (
    <>
      <PointMenu at={menu?.at ?? null} title={menu?.label ?? ""} onClose={() => setMenu(null)}>
        <DropdownMenuItem variant="destructive" onSelect={() => menu && cancelFromMenu(menu)}>
          Cancel
        </DropdownMenuItem>
      </PointMenu>
      {dialog}
      <RemoveStopDialog
        open={stopRemoval !== null}
        onOpenChange={(open) => !open && setStopRemoval(null)}
        market={market.symbol}
        onConfirm={() => stopRemoval && void cancelLine(stopRemoval.action, stopRemoval.label)}
      />
    </>
  );
}

function withoutKey(moved: Moved, id: string): Moved {
  const next = { ...moved };
  delete next[id];
  return next;
}

/** TP/SL known only from the position (no trigger row) can be moved but not cancelled. */
const cancellable = (action: LineAction) => action.kind !== "tpsl" || action.trigger !== undefined;

// ---- runners: authorize, send, report through toasts ----

/** An unconfirmed ("unknown") action may have landed: say so, never retry. */
function reportFailure(reason: string, e: unknown) {
  const err = toErrorDto(e);
  if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
  else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
}

/** The leg at its new trigger; keeps its limit price (none = market on trigger). */
function movedTpsl({ trigger }: TpslAction, to: number, market: Market): TpSl {
  const decimals = priceDecimals(market);
  return { triggerPrice: decimal(to, decimals), limitPrice: trigger?.price === undefined ? null : decimal(trigger.price, decimals) };
}

async function moveTpsl({ leg, position }: TpslAction, tpsl: TpSl, to: number, f: Format, revert: () => void) {
  const reason = `Move ${position.symbol} ${LEG_TAG[leg]} to ${f.price(to)}`;
  if (!(await approved(reason))) return revert();
  const [takeProfit, stopLoss] = leg === "takeProfit" ? [tpsl, undefined] : [undefined, tpsl];
  try {
    await source.setPositionTpsl(position.venue, position.symbol, position.side, takeProfit, stopLoss, "chart");
    toast.success(`${position.symbol} ${LEG_TAG[leg]} moved to ${f.price(to)}`);
  } catch (e) {
    revert();
    reportFailure(reason, e);
  }
}

async function cancelLine(action: LineAction, label: string) {
  const order = action.kind === "tpsl" ? action.trigger : action.order;
  if (!order) return;
  const reason = `Cancel ${order.symbol} ${label}`;
  if (!(await approved(reason))) return;
  try {
    await source.cancelOrder(order.venue, order.symbol, order.venueOrderId, "chart");
    toast.success(`Cancelled ${order.symbol} ${label}`);
  } catch (e) {
    reportFailure(reason, e);
  }
}
