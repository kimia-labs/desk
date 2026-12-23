import { formatNumber, formatUsd } from "@/lib/format";
import type { VenueAccount } from "@/model";

const line = "flex justify-between gap-2";

/** Spot coins, and the money kept apart per builder exchange. Neither is a position. */
export function VenueMoney({ account: { balances = [], pools = [] } }: { account: VenueAccount }) {
  if (balances.length + pools.length === 0) return null;
  return (
    <dl className="mt-2 flex flex-col gap-1 border-t border-line pt-2">
      {balances.length > 0 && <dt className="text-[11px] text-muted-foreground">Spot</dt>}
      {balances.map((b) => (
        <div key={`${b.token}:${b.symbol}`} className={line}>
          <dt>{b.token}</dt>
          <dd className="tabular-nums">
            {formatNumber(b.total, b.total < 1 ? 6 : 2)}
            {b.held > 0 && <span className="text-muted-foreground"> ({formatNumber(b.held, b.held < 1 ? 6 : 2)} in use)</span>}
            {b.usd !== undefined && <span className="ml-2 text-muted-foreground">{formatUsd(b.usd)}</span>}
          </dd>
        </div>
      ))}
      {pools.length > 0 && (
        <dt className="text-[11px] text-muted-foreground" title="Each builder exchange has its own balance. Move money between them on Hyperliquid.">
          Builder exchanges
        </dt>
      )}
      {pools.map((p) => (
        <div key={p.group} className={line}>
          <dt>{p.group}</dt>
          <dd className="tabular-nums">
            {formatUsd(p.equityUsd)} <span className="text-muted-foreground">({formatUsd(p.availableUsd)} available)</span>
          </dd>
        </div>
      ))}
    </dl>
  );
}
