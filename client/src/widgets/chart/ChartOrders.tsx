import { useCallback, useMemo, useRef, useState, type RefObject } from "react";
import type { Vela } from "@luxalgo/vela";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { source, toErrorDto } from "@/data/source";
import { authorize } from "@/lib/touchId";
import { decimal, orderOutcome } from "@/lib/trading";
import type { Market, OrderRequest, TpSl } from "@/model";
import { useAccount } from "@/store/account";
import {
  LEG_TAG,
  formatFor,
  orderLines,
  priceDecimals,
  pruneMoved,
  reducesPosition,
  snapToTick,
  type Format,
  type LineAction,
  type Moved,
  type RestingLimit,
} from "./orderLines";
import { PointMenu, type Point } from "./PointMenu";
import { useChartLines } from "./useChartLines";

// C4: the desk's positions and orders for the chart's perp market as lines. Drag TP/SL → moved
// at once (reverts on error); drag a limit → confirm, then cancel + re-place; click → Cancel menu.

type Props = { chart: Vela | null; market: Market; merged: boolean; pointer: RefObject<Point> };
type TpslAction = Extract<LineAction, { kind: "tpsl" }>;
type LimitMove = { id: string; order: RestingLimit; to: number; reduceOnly: boolean };
type LineMenu = { at: Point; label: string; action: LineAction };

export function ChartOrders({ chart, market, merged, pointer }: Props) {
  const desk = useAccount((s) => s.desk);
  const [moved, setMoved] = useState<Moved>({});
  const [limitMove, setLimitMove] = useState<LimitMove | null>(null);
  const [menu, setMenu] = useState<LineMenu | null>(null);
  const moveConfirmed = useRef(false);

  const scope = useMemo(() => ({ market, merged }), [market, merged]);
  const format = useMemo(() => formatFor(scope), [scope]);
  const lines = useMemo(() => orderLines(desk, scope, moved), [desk, scope, moved]);
  const liveMoves = pruneMoved(moved, lines);
  if (liveMoves !== moved) setMoved(liveMoves);

  const unmove = useCallback((id: string) => setMoved((m) => withoutKey(m, id)), []);

  const onMove = useCallback(
    (id: string, dropped: number) => {
      const action = lines.find((l) => l.id === id)?.action;
      if (!action) return;
      const to = snapToTick(dropped, market);
      if (to === action.deskPrice) return unmove(id);
      setMoved((m) => ({ ...m, [id]: { from: action.deskPrice, to } }));
      if (action.kind === "tpsl") return void moveTpsl(action, to, market, format, () => unmove(id));
      moveConfirmed.current = false;
      setLimitMove({ id, order: action.order, to, reduceOnly: reducesPosition(action.order, desk) });
    },
    [lines, market, format, unmove, desk],
  );

  const onClick = useCallback(
    (id: string) => {
      const line = lines.find((l) => l.id === id);
      if (line?.action && cancellable(line.action)) setMenu({ at: { ...pointer.current }, label: line.label, action: line.action });
    },
    [lines, pointer],
  );

  useChartLines(chart, lines, onMove, onClick);

  const confirmLimitMove = () => {
    if (!limitMove) return;
    moveConfirmed.current = true;
    void replaceLimit(limitMove, market, format, () => unmove(limitMove.id));
  };

  const closeLimitMove = (open: boolean) => {
    if (open || !limitMove) return;
    if (!moveConfirmed.current) unmove(limitMove.id);
    setLimitMove(null);
  };

  return (
    <>
      <PointMenu at={menu?.at ?? null} title={menu?.label ?? ""} onClose={() => setMenu(null)}>
        <DropdownMenuItem variant="destructive" onSelect={() => menu && void cancelLine(menu.action, menu.label)}>
          Cancel
        </DropdownMenuItem>
      </PointMenu>
      <ConfirmDialog
        open={limitMove !== null}
        onOpenChange={closeLimitMove}
        title="Move limit order"
        description={limitMove ? describeLimitMove(limitMove, format) : ""}
        confirmLabel="Move"
        onConfirm={confirmLimitMove}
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
const cancellable = (action: LineAction) => action.kind === "limit" || action.trigger !== undefined;

const describeLimitMove = ({ order, to }: LimitMove, f: Format) =>
  `Move limit ${order.side} ${f.size(order.size)} ${order.symbol} from ${f.price(order.price)} to ${f.price(to)}?`;

// ---- runners: authorize, send, report through toasts ----

async function approved(reason: string) {
  if (await authorize(reason)) return true;
  toast.info(`${reason}: cancelled`);
  return false;
}

/** An unconfirmed ("unknown") action may have landed: say so, never retry. */
function reportFailure(reason: string, e: unknown) {
  const err = toErrorDto(e);
  if (err.kind === "unknown") toast.warning(`${reason}: not confirmed. Check open orders before trying again.`, { duration: Infinity });
  else toast.error(`${reason} failed: ${err.message}`, { duration: Infinity });
}

/** Replaces the leg's trigger; keeps its limit price (none = market on trigger). */
async function moveTpsl({ leg, position, trigger }: TpslAction, to: number, market: Market, f: Format, revert: () => void) {
  const reason = `Move ${position.symbol} ${LEG_TAG[leg]} to ${f.price(to)}`;
  if (!(await approved(reason))) return revert();
  const decimals = priceDecimals(market);
  const tpsl: TpSl = { triggerPrice: decimal(to, decimals), limitPrice: trigger?.price === undefined ? null : decimal(trigger.price, decimals) };
  const [takeProfit, stopLoss] = leg === "takeProfit" ? [tpsl, undefined] : [undefined, tpsl];
  try {
    await source.setPositionTpsl(position.venue, position.symbol, position.side, takeProfit, stopLoss);
    toast.success(`${position.symbol} ${LEG_TAG[leg]} moved to ${f.price(to)}`);
  } catch (e) {
    revert();
    reportFailure(reason, e);
  }
}

/**
 * Same side and remaining size at the new price, new clientId. OpenOrder doesn't carry
 * TIF or leverage, so the replacement is a GTC limit; reduce-only is inferred (reducesPosition).
 */
function replacementOrder({ order, to, reduceOnly }: LimitMove, market: Market, f: Format): OrderRequest {
  return {
    clientId: crypto.randomUUID(),
    symbol: order.symbol,
    side: order.side,
    kind: { type: "limit", price: decimal(to, priceDecimals(market)), tif: "gtc" },
    size: { unit: "base", value: f.size(order.size) },
    reduceOnly,
  };
}

/** Cancel first; the new order goes out only once the old one is gone (never two resting). */
async function replaceLimit(move: LimitMove, market: Market, f: Format, revert: () => void) {
  const { order, to } = move;
  const describe = `limit ${order.side} ${f.size(order.size)} ${order.symbol}`;
  const reason = `Move ${describe} to ${f.price(to)}`;
  if (!(await approved(reason))) return revert();
  try {
    await source.cancelOrder(order.venue, order.symbol, order.venueOrderId);
  } catch (e) {
    revert();
    return reportFailure(reason, e);
  }
  try {
    const result = await source.placeOrder(order.venue, replacementOrder(move, market, f));
    const outcome = orderOutcome(result, describe, order.size, f.price(result.avgPrice ?? to));
    toast[outcome.level](outcome.text);
  } catch (e) {
    reportFailure(`${reason}: old order cancelled, replacement`, e);
  }
}

async function cancelLine(action: LineAction, label: string) {
  const order = action.kind === "limit" ? action.order : action.trigger;
  if (!order) return;
  const reason = `Cancel ${order.symbol} ${label}`;
  if (!(await approved(reason))) return;
  try {
    await source.cancelOrder(order.venue, order.symbol, order.venueOrderId);
    toast.success(`Cancelled ${order.symbol} ${label}`);
  } catch (e) {
    reportFailure(reason, e);
  }
}
