import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { NumericInput } from "@/components/ui/numeric-input";
import { useAsk } from "@/components/useAsk";
import { describeMove, guardFor, isStopEntry, moveBlock, moveNote, moveOrder, movedPrice, type OrderChange } from "@/lib/moveOrder";
import { TPSL_LABEL, findTpslRows, setTpsl, tpslLegOf } from "@/lib/tradeActions";
import { decimal, priceError, stepDecimals } from "@/lib/trading";
import type { Market, OpenOrder, Position, TpSl } from "@/model";
import { useAccount } from "@/store/account";
import { exitNote } from "@/widgets/positions/TpslCell";
import { tpslError } from "@/widgets/positions/positionMath";

const SIZE_DECIMALS_WITHOUT_LOT = 6;
const FIELD = "h-6 w-24 px-1.5 text-[12px] tabular-nums";

const accountOf = (o: OpenOrder) => useAccount.getState().desk?.venues.find((v) => v.venue === o.venue);

/** The position an exit row belongs to, when that row is the whole leg: an exit of one part can't be moved alone. */
function exitOwner(order: OpenOrder): Position | undefined {
  const leg = tpslLegOf(order);
  const account = accountOf(order);
  if (!leg || !account) return undefined;
  return account.positions.find((p) => p.kind === "perp" && p.symbol === order.symbol && p[leg] !== undefined && findTpslRows(account.openOrders, p, leg).length === 1);
}

/** Whether the row offers Edit: limits, stops that open, and a position's own TP / SL. */
export function isEditable(order: OpenOrder, market: Market | undefined): boolean {
  if (market?.kind !== "perp" || !["open", "partially_filled"].includes(order.status)) return false;
  return tpslLegOf(order) ? exitOwner(order) !== undefined : isStopEntry(order) || (order.orderType === "limit" && order.price !== undefined);
}

/** What was typed over the order's own price and size; null = nothing changed. */
export function typedChange(typed: { price: string; size: string }, shown: { price: string; size: string }): OrderChange | null {
  const price = typed.price === shown.price ? undefined : Number(typed.price);
  const size = typed.size === shown.size ? undefined : Number(typed.size);
  return price === undefined && size === undefined ? null : { price, size };
}

/** Price and size boxes in place of the row's own numbers. Enter saves, Esc puts the numbers back. */
export function OrderEditor({ order, market, onDone }: { order: OpenOrder; market: Market; onDone: () => void }) {
  const leg = tpslLegOf(order);
  const priceDecimals = stepDecimals(market.tick, market.decimals);
  const sizeDecimals = stepDecimals(market.lot, SIZE_DECIMALS_WITHOUT_LOT);
  // the order as it was when editing began: a fill meanwhile must not rewrite what is being typed
  const [was] = useState(order);
  const [shown] = useState({ price: decimal((leg ? order.triggerPrice : movedPrice(order)) ?? 0, priceDecimals), size: decimal(order.size, sizeDecimals) });
  const [typed, setTyped] = useState(shown);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { ask, dialog } = useAsk();

  const save = async (run: () => Promise<boolean>) => {
    setSaving(true);
    const isDone = await run();
    setSaving(false);
    if (isDone) onDone();
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (saving) return;
    const change = typedChange(typed, shown);
    if (!change) return onDone();
    if (leg) return submitExit(change.price ?? 0);
    const guard = guardFor(was);
    const blocked = moveBlock(was, change, market, guard.quote);
    setError(blocked);
    if (blocked) return;
    ask(moveNote(was, change, guard), { title: `${describeMove(was, change, market)}?`, confirmLabel: "Move", run: () => void save(() => moveOrder(was, change, market)) });
  };

  const submitExit = (trigger: number) => {
    const position = exitOwner(order);
    if (!leg || !position) return setError("This position is closed");
    const problem = priceError(trigger, market.tick) ?? tpslError(leg, trigger, position.mark, position.side);
    setError(problem);
    if (problem) return;
    const limitPrice = order.orderType.endsWith("_limit") && order.price !== undefined ? decimal(order.price, priceDecimals) : null;
    const legs: Partial<Record<typeof leg, TpSl>> = { [leg]: { triggerPrice: typed.price, limitPrice } };
    ask(exitNote(position, legs), { title: `Move ${TPSL_LABEL[leg]}?`, confirmLabel: "Move", run: () => void save(() => setTpsl(position, legs)) });
  };

  return (
    <form onSubmit={submit} onKeyDown={(e) => e.key === "Escape" && !saving && (e.stopPropagation(), onDone())} className="flex flex-wrap items-center gap-1.5">
      <NumericInput autoFocus decimals={priceDecimals} aria-label={`New price for ${order.symbol} order`} disabled={saving} value={typed.price} onChange={(price) => setTyped({ ...typed, price })} className={FIELD} />
      {/* an exit covers what its position needs */}
      {leg ? null : <NumericInput decimals={sizeDecimals} aria-label={`New size for ${order.symbol} order`} disabled={saving} value={typed.size} onChange={(size) => setTyped({ ...typed, size })} className={FIELD} />}
      <Button type="submit" size="xs" disabled={saving}>
        {saving ? "Saving…" : "Save"}
      </Button>
      <Button size="xs" variant="ghost" type="button" disabled={saving} onClick={onDone}>
        Back
      </Button>
      {error ? (
        <p role="alert" className="text-[11px] text-neg">
          {error}
        </p>
      ) : null}
      {dialog}
    </form>
  );
}
