import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { source, toErrorDto } from "@/data/source";
import type { SpotOrder, SpotOrderKind } from "@/gen";
import { formatNumber, formatUsd } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { useAccount } from "@/store/account";
import { isOpenOrder, refreshSpotOrders, useSpotOrders } from "@/store/spotOrders";

const POLL_MS = 5_000;
const RECENT = 3;

export const KIND_LABEL: Record<SpotOrderKind, string> = { buy_below: "Buy below", sell_above: "Sell above", stop_loss: "Stop-loss" };
const STATUS_TEXT: Record<SpotOrder["status"], string> = { waiting: "Waiting", sending: "Sending", unknown: "Not confirmed", filled: "Filled", failed: "Failed", cancelled: "Cancelled" };

const cancel = (o: SpotOrder) =>
  source
    .spotOrderCancel(o.id)
    .catch((e: unknown) => void toast.error(toErrorDto(e).message))
    .finally(() => void refreshSpotOrders().catch(() => {}));

export function usePolledSpotOrders(): SpotOrder[] {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  usePoll(refreshSpotOrders, POLL_MS, [pubkey]);
  return useSpotOrders((s) => s.orders);
}

/** The wallet's spot orders: open ones, then the last few that ended. `mint`: one token's only. */
export function SpotOrders({ mint }: { mint?: string }) {
  const orders = usePolledSpotOrders().filter((o) => !mint || o.mint === mint);
  return <SpotOrderRows orders={orders} />;
}

export function SpotOrderRows({ orders }: { orders: SpotOrder[] }) {
  const shown = [...orders.filter(isOpenOrder), ...orders.filter((o) => !isOpenOrder(o)).slice(0, RECENT)];
  if (shown.length === 0) return null;
  return (
    <section aria-label="Spot orders" className="flex flex-col gap-1.5 text-[12px]">
      <span className="text-muted-foreground">Spot orders, only while Desk is open and unlocked</span>
      <ul className="flex flex-col">
        {shown.map((o) => (
          <li key={o.id} className="flex items-center gap-2 border-b border-line py-1.5 last:border-b-0">
            <div className="flex min-w-0 flex-1 flex-col">
              <span className="truncate">
                {KIND_LABEL[o.kind]} {o.ticker} at {formatUsd(o.price, 8)}
              </span>
              <span className="tabular-nums text-muted-foreground">
                {o.kind === "buy_below" ? `Spend ${formatNumber(Number(o.amount), 4)} ${o.money === "sol" ? "SOL" : "USDC"}` : `Sell ${formatNumber(Number(o.amount), 4)}`} · {STATUS_TEXT[o.status]}
                {o.avgPrice !== null && ` at ${formatUsd(o.avgPrice, 8)}`}
              </span>
              {o.note && <span className="text-warn">{o.note}</span>}
            </div>
            {o.status === "waiting" && (
              <Button size="xs" variant="ghost" onClick={() => void cancel(o)}>
                Cancel
              </Button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}
