import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { VenueLogo } from "@/components/market";
import { formatCents, formatNumber } from "@/lib/format";
import { TPSL_LABEL, tpslLegOf } from "@/lib/tradeActions";
import { cn } from "@/lib/utils";
import type { OpenOrder } from "@/model";
import { source, toErrorDto } from "@/data/source";
import { marketById } from "@/store/market";

const th = "px-2 py-1.5 text-left font-normal text-muted-foreground";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "font-mono tabular-nums";
const sizeText = (size: number) => formatNumber(size, size < 1 ? 4 : 2);

const STATUS_LABEL: Record<OpenOrder["status"], string> = {
  open: "Open",
  pending: "Pending",
  partially_filled: "Partly filled",
  filled: "Filled",
  cancelled: "Cancelled",
  rejected: "Rejected",
};

export function OrdersTable({ orders, className }: { orders: OpenOrder[]; className?: string }) {
  return (
    <table className={cn("w-full", className)}>
      <caption className="pb-1 text-left text-muted-foreground">Open orders</caption>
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
        {orders.map((o) => {
          const market = marketById(`${o.venue}:${o.symbol}`);
          const isPrediction = market?.kind === "prediction";
          const decimals = market?.decimals ?? 2;
          const leg = tpslLegOf(o);
          const side = o.outcome ? `${o.side} ${o.outcome}` : o.side === "buy" ? "Long" : "Short";
          return (
            <tr key={o.venueOrderId} className="hover:bg-panel-2/50">
              <td className={cn(td, "max-w-64 truncate font-medium")} title={market?.name}>
                <span className="inline-flex items-center gap-1.5">
                  <VenueLogo venue={o.venue} /> {market?.name ?? o.symbol}
                </span>
              </td>
              <td className={cn(td, "capitalize")}>{side}</td>
              <td className={cn(td, num)}>
                {leg && o.triggerPrice !== undefined ? `${TPSL_LABEL[leg]} @ ${formatNumber(o.triggerPrice, decimals)} · ` : null}
                {o.price === undefined ? "Market" : isPrediction ? formatCents(o.price) : formatNumber(o.price, decimals)}
              </td>
              <td className={cn(td, num)}>{sizeText(o.size)}</td>
              <td className={td}>{STATUS_LABEL[o.status]}</td>
              <td className={cn(td, "text-right")}>
                {/* Jupiter Predict pending orders can't be cancelled */}
                {o.status !== "pending" && <CancelButton order={o} label={market?.name ?? o.symbol} />}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function CancelButton({ order, label }: { order: OpenOrder; label: string }) {
  const [pending, setPending] = useState(false);
  const cancel = async () => {
    setPending(true);
    try {
      await source.cancelOrder(order.venue, order.symbol, order.venueOrderId);
      toast.success(`Cancelled order · ${label}`);
    } catch (e) {
      toast.error(`Cancel failed: ${toErrorDto(e).message}`);
    } finally {
      setPending(false);
    }
  };
  return (
    <Button size="xs" variant="secondary" disabled={pending} aria-label={`Cancel order ${label}`} onClick={cancel}>
      {pending ? "Cancelling…" : "Cancel"}
    </Button>
  );
}
