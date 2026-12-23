import { useState } from "react";
import { create } from "zustand";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { CoinIcon, VenueLogo } from "@/components/market";
import { Button } from "@/components/ui/button";
import { formatNumber, formatSignedUsd } from "@/lib/format";
import { flattenPlan, isSettling, netExposures, netText, type FlattenPlan, type Net, type Sent } from "@/lib/netExposure";
import { flattenNet, orderText, plural } from "@/lib/tradeActions";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Position } from "@/model";
import { canTrade, useAccount, useDesk, usePositions } from "@/store/account";
import { marketById } from "@/store/market";
import { usePairs } from "@/store/pairs";
import { useSampledTickers } from "@/store/useSampledTickers";

const th = "px-2 py-1.5 text-left font-normal whitespace-nowrap text-muted-foreground";
const td = "px-2 py-1.5 whitespace-nowrap";
const num = "tabular-nums";
const marketIdOf = (p: Position) => `${p.venue}:${p.symbol}`;

/** How long a flatten waits for positions to move before it can be sent again (an order may not have landed). */
const SETTLE_MS = 30_000;

/** Per coin, shared by every Positions widget so none can send the same flatten twice. */
const useSent = create<Record<string, Sent>>()(() => ({}));

async function flatten(coin: string, plan: FlattenPlan) {
  const positions = useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [];
  if ("blocked" in plan || isSettling(useSent.getState()[coin], positions, Date.now())) return;
  const legs = plan.orders.map((o) => o.position);
  useSent.setState({ [coin]: { legs, until: Infinity } });
  let isSent = true;
  try {
    isSent = await flattenNet(coin, plan.orders);
  } finally {
    useSent.setState({ [coin]: { legs, until: isSent ? Date.now() + SETTLE_MS : 0 } });
  }
}

/** Net perp size per coin over all venues, the legs behind it, and a reduce-only flatten. */
export function NetExposure() {
  const positions = usePositions();
  const { venues } = useDesk();
  const isTradable = useAccount((s) => canTrade(s.wallet));
  const pairs = usePairs((s) => s.pairs);
  const tickers = useSampledTickers();
  const sent = useSent();
  const now = useNow();
  return (
    <table className="mt-4 w-full">
      <caption className="pb-1 text-left text-muted-foreground">Net exposure · perps only, wallet spot not counted</caption>
      <thead className="border-b border-line">
        <tr>
          <th className={th}>Coin</th>
          <th className={th}>Net size</th>
          <th className={th}>Net USD</th>
          <th className={th}>Legs</th>
          <th className={cn(th, "w-full")}>
            <span className="sr-only">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {netExposures(positions).map((net) => (
          <tr key={net.coin} className="hover:bg-panel-2/50">
            <td className={cn(td, "font-medium")}>
              <span className="inline-flex items-center gap-1.5">
                <CoinIcon symbol={net.coin} size={16} /> {net.coin}
              </span>
            </td>
            <td className={cn(td, num, "first-letter:uppercase", net.size > 0 && "text-pos", net.size < 0 && "text-neg")}>{netText(net.size)}</td>
            <td className={cn(td, num)}>{net.price === undefined ? "—" : formatSignedUsd(net.size * net.price)}</td>
            <td className={td}>
              <Legs net={net} />
            </td>
            <td className={td}>
              {net.size !== 0 && isTradable && (
                <FlattenAction
                  net={net}
                  isWaiting={isSettling(sent[net.coin], positions, now)}
                  plan={flattenPlan(net, venues, pairs, (p) => ({ market: marketById(marketIdOf(p)), ticker: tickers[marketIdOf(p)] }))}
                />
              )}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Legs({ net }: { net: Net }) {
  return (
    <span className="inline-flex items-center gap-3">
      {net.legs.map(({ position: p, size }) => (
        <span key={`${marketIdOf(p)}:${p.side}`} className="inline-flex items-center gap-1" title={`${VENUE_LABEL[p.venue]} ${p.side}`}>
          <VenueLogo venue={p.venue} />
          <span className={p.side === "long" ? "text-pos" : "text-neg"}>{p.side === "long" ? "L" : "S"}</span>
          <span className={num}>{formatNumber(size, size < 1 ? 4 : 2)}</span>
        </span>
      ))}
    </span>
  );
}

/** What the confirmation says: every order as it will be sent, and what stays open. */
function describe(net: Net, plan: FlattenPlan) {
  if ("blocked" in plan) return plan.blocked;
  const orders = `${plural(plan.orders.length, "reduce-only market order")}: ${plan.orders.map((o) => orderText(o.position, o.order)).join(", ")}.`;
  const left = plan.left > 0 ? ` Leaves ${netText(Math.sign(net.size) * plan.left)} ${net.coin} (lot size or venue minimum).` : "";
  return `${orders}${left} Wallet spot isn't counted.`;
}

/** The button, or in its place why the net can't be flattened now. */
function FlattenAction({ net, plan, isWaiting }: { net: Net; plan: FlattenPlan; isWaiting: boolean }) {
  const [open, setOpen] = useState(false);
  const blocked = isWaiting ? "Waiting for positions to update" : "blocked" in plan ? plan.blocked : null;
  // closed for good, so it never pops back up by itself once the block lifts
  if (open && blocked) setOpen(false);
  return (
    <>
      {blocked ? (
        <span className="text-muted-foreground">{blocked}</span>
      ) : (
        <Button size="xs" variant="secondary" aria-label={`Flatten ${net.coin} net`} onClick={() => setOpen(true)}>
          Flatten net
        </Button>
      )}
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title={`Flatten ${net.coin} net ${netText(net.size)}?`}
        description={describe(net, plan)}
        confirmLabel="Flatten net"
        onConfirm={() => void flatten(net.coin, plan)}
        focusConfirm
      />
    </>
  );
}
