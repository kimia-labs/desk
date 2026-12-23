import { useState } from "react";
import { toast } from "sonner";
import { MarketName } from "@/components/MarketName";
import { OrderEditor, isEditable } from "@/components/OrderEditor";
import { Button } from "@/components/ui/button";
import { formatCents, formatNumber } from "@/lib/format";
import { RemoveStopDialog } from "@/components/RemoveStopDialog";
import { cancelOrder, tpslLegOf, triggerLabel } from "@/lib/tradeActions";
import { cn } from "@/lib/utils";
import type { OpenOrder } from "@/model";
import { marketById } from "@/store/market";

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "tabular-nums";
const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);

const STATUS_LABEL: Record<OpenOrder["status"], string> = {
  open: "Open",
  pending: "Pending",
  partially_filled: "Partly filled",
  filled: "Filled",
  cancelled: "Cancelled",
  rejected: "Rejected",
};

const isSpotOrder = (o: OpenOrder) => marketById(`${o.venue}:${o.symbol}`)?.kind === "spot" || o.symbol.startsWith("@");

/** What the order does: a reduce-only sell closes a long, it never opens a short. */
export function sideText(o: OpenOrder): string {
  if (o.outcome) return `${o.side} ${o.outcome}`;
  if (isSpotOrder(o)) return o.side === "sell" ? "Sell" : "Buy";
  if (o.reduceOnly) return o.side === "sell" ? "Close long" : "Close short";
  return o.side === "buy" ? "Long" : "Short";
}

export function OrdersTable({ orders }: { orders: OpenOrder[] }) {
  return (
    <table className="w-full" aria-label="Open orders">
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Market</th>
          <th className={th}>Side</th>
          <th className={th}>Price</th>
          <th className={th}>Size</th>
          <th className={th}>Status</th>
          <th className={th}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {orders.map((o) => (
          <OrderRow key={`${o.venue}:${o.venueOrderId}:${o.triggerPrice ?? ""}`} order={o} />
        ))}
      </tbody>
    </table>
  );
}

function OrderRow({ order: o }: { order: OpenOrder }) {
  const [editing, setEditing] = useState(false);
  const market = marketById(`${o.venue}:${o.symbol}`);
  const isPrediction = market?.kind === "prediction";
  const decimals = market?.decimals ?? 2;
  const trigger = triggerLabel(o);
  const label = market?.name ?? o.symbol;
  return (
    <tr className="hover:bg-panel-2/50">
      <td className={cn(td, "max-w-64 truncate font-medium")} title={market?.name}>
        <MarketName venue={o.venue} symbol={o.symbol} />
      </td>
      <td className={cn(td, o.outcome && "capitalize")}>{sideText(o)}</td>
      {editing && market ? (
        <td colSpan={4} className={td}>
          <OrderEditor order={o} market={market} onDone={() => setEditing(false)} />
        </td>
      ) : (
        <>
          <td className={cn(td, num)}>
            {trigger && o.triggerPrice !== undefined ? `${trigger} @ ${formatNumber(o.triggerPrice, decimals)} · ` : null}
            {o.price === undefined ? "Market" : isPrediction ? formatCents(o.price) : formatNumber(o.price, decimals)}
          </td>
          <td className={cn(td, num)}>{sizeText(o.size)}</td>
          <td className={td}>{STATUS_LABEL[o.status]}</td>
          <td className={cn(td, "text-right")}>
            {isEditable(o, market) && (
              <Button size="xs" variant="ghost" aria-label={`Edit order ${label}`} onClick={() => setEditing(true)}>
                Edit
              </Button>
            )}
            {/* Jupiter Predict pending orders can't be cancelled */}
            {o.status !== "pending" && <CancelButton order={o} label={label} />}
          </td>
        </>
      )}
    </tr>
  );
}

function CancelButton({ order, label }: { order: OpenOrder; label: string }) {
  const [pending, setPending] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const cancel = async () => {
    setPending(true);
    if (await cancelOrder(order, `Cancel order ${label}`)) toast.success(`Cancelled order · ${label}`);
    setPending(false);
  };
  return (
    <>
      <Button
        size="xs"
        variant="secondary"
        disabled={pending}
        aria-label={`Cancel order ${label}`}
        onClick={() => (tpslLegOf(order) === "stopLoss" ? setConfirming(true) : void cancel())}
      >
        {pending ? "Cancelling…" : "Cancel"}
      </Button>
      <RemoveStopDialog open={confirming} onOpenChange={setConfirming} market={label} onConfirm={() => void cancel()} />
    </>
  );
}
