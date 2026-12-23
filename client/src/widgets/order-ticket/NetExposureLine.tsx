import { formatUsd } from "@/lib/format";
import { coinOf, netAfter, netExposures, netText, reduceOnlyDelta } from "@/lib/netExposure";
import type { Market } from "@/model";
import { usePositions } from "@/store/account";

/** The coin's net across perp venues, now and after this order. `delta`: signed order size in the market's units. */
export function NetExposureLine({ market, delta, reduceOnly }: { market: Market; delta: number; reduceOnly: boolean }) {
  const positions = usePositions();
  if (market.kind !== "perp") return null;
  const { coin, units } = coinOf(market);
  const net = netExposures(positions).find((n) => n.coin === coin);
  if (!net) return null;
  const change = reduceOnly ? reduceOnlyDelta(positions, market, delta) : delta;
  const after = netAfter(net, change * units);
  return (
    <p className="flex flex-wrap items-baseline justify-between gap-x-2 px-3">
      <span className="text-muted-foreground">Net {coin}, all perps</span>
      <span className="tabular-nums">
        {netText(net.size)}
        {change !== 0 && ` → ${netText(after)}`}
        {net.price !== undefined && after !== 0 && ` (${formatUsd(Math.abs(after) * net.price)})`}
      </span>
    </p>
  );
}
