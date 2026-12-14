import { useState } from "react";
import { WalletGate, WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatNumber, formatSignedUsd, formatUsd, shortKey } from "@/lib/format";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import type { LpPosition } from "@/model";
import { useAccount } from "@/store/account";
import { useSettings } from "@/store/settings";
import type { WidgetModule } from "@/widgets/types";

// RPC reads, not CoinGecko credits; a minute keeps fees fresh enough.
const POLL_MS = 60_000;
export const NOT_READ = "Orca only. Raydium CLMM and Meteora DLMM are not read.";

const th = "px-3 py-1 font-normal";
const num = "px-3 py-1 text-right font-mono tabular-nums";
const MASK = "••••";

/** Orca positions of the connected wallet; shared with the portfolio LP section. */
export function LpPositions() {
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const [retry, setRetry] = useState(0);
  const poll = usePoll(() => source.lpPositions(), POLL_MS, [pubkey, retry]);

  if (poll.loading) return <WidgetLoading rows={3} />;
  if (poll.error && !poll.data) return <WidgetError message={poll.error.message} onRetry={() => setRetry((n) => n + 1)} />;
  if (!poll.data?.length) return <WidgetEmpty message={`No LP positions. ${NOT_READ}`} />;
  return (
    <table className="w-full text-[12px]">
      <thead className="text-muted-foreground">
        <tr>
          <th className={cn(th, "text-left")}>Pool</th>
          <th className={cn(th, "text-right")}>Range</th>
          <th className={cn(th, "text-right")}>Value</th>
          <th className={cn(th, "text-right")}>Fees</th>
          <th className={cn(th, "text-right")}>IL</th>
        </tr>
      </thead>
      <tbody>
        {poll.data.map((p) => (
          <Row key={p.positionId} p={p} />
        ))}
      </tbody>
    </table>
  );
}

function Row({ p }: { p: LpPosition }) {
  const hide = useSettings((s) => s.hideBalances);
  const usd = (v?: number) => (v === undefined ? "—" : hide ? MASK : formatUsd(v));
  const il = p.valueUsd !== undefined && p.depositedUsd !== undefined ? p.valueUsd - p.depositedUsd : undefined;
  const range = p.lowerPx !== undefined && p.upperPx !== undefined ? `${formatNumber(p.lowerPx, 4)}–${formatNumber(p.upperPx, 4)}` : "—";
  return (
    <tr className="border-t border-line">
      <td className="px-3 py-1">
        <span className="font-mono">{shortKey(p.pool)}</span> <span className="capitalize text-muted-foreground">{p.protocol}</span>
      </td>
      <td className={num}>
        {range}{" "}
        {p.inRange !== undefined && <span className={p.inRange ? "text-pos" : "text-warn"}>{p.inRange ? "in" : "out"}</span>}
      </td>
      <td className={num}>{usd(p.valueUsd)}</td>
      <td className={num}>{usd(p.feesUsd)}</td>
      <td className={cn(num, il === undefined ? "text-muted-foreground" : il >= 0 ? "text-pos" : "text-neg")}>{il === undefined ? "IL n/a" : hide ? MASK : formatSignedUsd(il)}</td>
    </tr>
  );
}

const lpPositions: WidgetModule<Record<string, never>> = {
  type: "lp-positions",
  title: "LP positions",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 5, h: 10 },
  minSize: { w: 4, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">{NOT_READ}</p>,
  View: () => (
    <WalletGate action="see your LP positions">
      <div className="h-full overflow-auto">
        <LpPositions />
      </div>
    </WalletGate>
  ),
};

export default lpPositions;
