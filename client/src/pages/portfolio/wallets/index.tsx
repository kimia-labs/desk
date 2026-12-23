import { useState } from "react";
import { Button } from "@/components/ui/button";
import { cgErrorCopy } from "@/board/WidgetStates";
import { source } from "@/data/source";
import { formatSignedUsd } from "@/lib/format";
import { periodPnl } from "@/lib/portfolio";
import { usePoll } from "@/lib/usePoll";
import { cn } from "@/lib/utils";
import { Panel } from "@/pages/portfolio/Panel";
import { EQUITY_RANGES, maskAmount, rangeStart, type EquityRange } from "@/pages/portfolio/portfolioMath";
import { useAccount, useDesk } from "@/store/account";
import { useSettings } from "@/store/settings";
import { useFills } from "@/widgets/fills";

const POLL_MS = 300_000;

/** Period PnL across perps, predictions, fills and LP; CoinGecko wallet PnL on its own line. */
export function WalletsSection() {
  const [range, setRange] = useState<EquityRange>("7d");
  const desk = useDesk();
  const pubkey = useAccount((s) => s.wallet.pubkey);
  const { fills } = useFills();
  const lp = usePoll(() => source.lpPositions(), POLL_MS, []);
  const wallet = usePoll(() => (pubkey ? source.walletPnl(pubkey) : Promise.resolve(undefined)), POLL_MS, [pubkey]);
  const pnl = periodPnl(desk, fills ?? [], lp.data ?? [], rangeStart(range, Date.now()));

  const aside = EQUITY_RANGES.map((r) => (
    <Button key={r} size="xs" variant={r === range ? "secondary" : "ghost"} aria-pressed={r === range} onClick={() => setRange(r)}>
      {r}
    </Button>
  ));
  return (
    <Panel title="PnL" aside={aside}>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-1 p-4 text-[12px] sm:grid-cols-3 lg:grid-cols-6">
        <Line label={`Period total · ${range}`} value={pnl.total} big />
        <Line label="Perps uPnL" value={pnl.perps} />
        <Line label="Predictions uPnL" value={pnl.predictions} />
        <Line label="Realized (fills)" value={pnl.realized} />
        <Line label="LP fees + value" value={lp.error ? undefined : pnl.lp} />
        <div className="flex flex-col">
          <dt className="text-muted-foreground">Wallet PnL · all-time (CoinGecko)</dt>
          {wallet.error ? (
            <dd className="text-muted-foreground">{cgErrorCopy(wallet.error)}</dd>
          ) : (
            <Amount value={wallet.data && wallet.data.realizedUsd + wallet.data.unrealizedUsd} />
          )}
        </div>
      </dl>
    </Panel>
  );
}

function Line({ label, value, big }: { label: string; value?: number; big?: boolean }) {
  return (
    <div className="flex flex-col">
      <dt className="text-muted-foreground">{label}</dt>
      <Amount value={value} big={big} />
    </div>
  );
}

function Amount({ value, big }: { value?: number; big?: boolean }) {
  const hidden = useSettings((s) => s.hideBalances);
  if (value === undefined) return <dd className="font-mono text-muted-foreground">—</dd>;
  return (
    <dd className={cn("font-mono tabular-nums", value >= 0 ? "text-pos" : "text-neg", big && "text-[15px] font-medium")}>
      {maskAmount(formatSignedUsd(value), hidden)}
    </dd>
  );
}
