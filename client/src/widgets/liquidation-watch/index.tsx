import { useEffect, useMemo, useRef } from "react";
import { VenueLogo } from "@/components/market";
import { FeedGate, WalletGate, WidgetEmpty } from "@/board/WidgetStates";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Venue } from "@/model";
import { usePositions } from "@/store/account";
import { pushAlert } from "@/store/alerts";
import { marketById } from "@/store/market";
import { liqHealth, type Health } from "@/widgets/margin/marginMath";
import type { WidgetModule } from "@/widgets/types";
import { crossings, watchRows } from "./watch";

type Config = Record<string, never>;

const PERP_VENUES: Venue[] = ["pacifica", "phoenix"];
const HEALTH_TEXT: Record<Health, string> = { ok: "text-pos", warn: "text-warn", danger: "text-neg" };

function LiquidationWatch() {
  const positions = usePositions();
  const rows = useMemo(() => watchRows(positions), [positions]);
  const alerted = useRef<ReadonlySet<string>>(new Set());

  useEffect(() => {
    const next = crossings(rows, alerted.current);
    alerted.current = next.alerted;
    // key matches the Alerts liquidation rule so both dedupe
    for (const { key, position, distance } of next.fire) {
      pushAlert("liquidation", `liquidation:${key}`, `${marketById(`${position.venue}:${position.symbol}`)?.name ?? position.symbol} ${position.side} is ${formatNumber(distance * 100, 1)}% from liquidation`);
    }
  }, [rows]);

  if (rows.length === 0) return <WidgetEmpty message="No perps with a liquidation price" />;
  return (
    <table className="w-full text-[12px]">
      <thead className="text-muted-foreground">
        <tr>
          <th className="px-3 py-1 text-left font-normal">Market</th>
          <th className="px-3 py-1 text-right font-normal">Mark</th>
          <th className="px-3 py-1 text-right font-normal">Liq</th>
          <th className="px-3 py-1 text-right font-normal">Distance</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(({ key, position, distance }) => {
          const market = marketById(`${position.venue}:${position.symbol}`);
          const decimals = market?.decimals ?? 2;
          return (
            <tr key={key} className="border-t border-line">
              <td className="flex items-center gap-2 px-3 py-1">
                <VenueLogo venue={position.venue} />
                <span>{market?.name ?? position.symbol}</span>
                <span className="capitalize text-muted-foreground">{position.side}</span>
              </td>
              <td className="px-3 py-1 text-right font-mono tabular-nums">{formatNumber(position.mark, decimals)}</td>
              <td className="px-3 py-1 text-right font-mono tabular-nums">{formatNumber(position.liqPx ?? 0, decimals)}</td>
              <td className={cn("px-3 py-1 text-right font-mono tabular-nums", HEALTH_TEXT[liqHealth(distance)])}>{formatNumber(distance * 100, 1)}%</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const liquidationWatch: WidgetModule<Config> = {
  type: "liquidation-watch",
  title: "Liquidation watch",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Perps by distance to liquidation. Alerts once at 15%, re-arms above 17%.</p>,
  View: () => (
    <WalletGate action="watch liquidations">
      <FeedGate venues={PERP_VENUES} partial>
        <div className="h-full overflow-auto">
          <LiquidationWatch />
        </div>
      </FeedGate>
    </WalletGate>
  ),
};

export default liquidationWatch;
