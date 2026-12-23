import { useCallback, useMemo, useState, type RefObject } from "react";
import type { Vela } from "@luxalgo/vela";
import { toast } from "sonner";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { formatNumber } from "@/lib/format";
import type { Market } from "@/model";
import { movePriceRule, removeRule, useAlerts } from "@/store/alerts";
import { useMarket } from "@/store/market";
import { MUTED } from "./colors";
import { priceDecimals, snapToTick } from "./orderLines";
import { PointMenu, type Point } from "./PointMenu";
import { alertAt, type PriceRule } from "./priceActions";
import { useChartLines, type ChartLine } from "./useChartLines";

/** This market's price alerts as lines: drag moves one, a click offers to remove it. */
export function ChartAlerts({ chart, market, pointer }: { chart: Vela | null; market: Market; pointer: RefObject<Point> }) {
  const rules = useAlerts((s) => s.rules);
  const [menu, setMenu] = useState<{ at: Point; id: string } | null>(null);
  // a refused drag draws the lines again where they were
  const [refused, setRefused] = useState(0);
  const lines = useMemo(
    () =>
      rules
        .filter((r): r is { id: string } & PriceRule => r.kind === "price" && r.marketId === market.id)
        .map((r): ChartLine => ({ id: r.id, price: r.px, color: MUTED, label: `Alert ${formatNumber(r.px, priceDecimals(market))}`, draggable: true, lineStyle: "dotted" })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [rules, market, refused],
  );
  const onMove = useCallback(
    (id: string, dropped: number) => {
      const to = alertAt(snapToTick(dropped, market), useMarket.getState().tickers[market.id]?.last);
      if (to) return movePriceRule(id, to);
      toast.error("Alert not moved: the price is there already");
      setRefused((n) => n + 1);
    },
    [market],
  );
  const onClick = useCallback((id: string) => setMenu({ at: { ...pointer.current }, id }), [pointer]);
  useChartLines(chart, lines, onMove, onClick);

  return (
    <PointMenu at={menu?.at ?? null} title="Price alert" onClose={() => setMenu(null)}>
      <DropdownMenuItem variant="destructive" onSelect={() => menu && removeRule(menu.id)}>
        Remove
      </DropdownMenuItem>
    </PointMenu>
  );
}
