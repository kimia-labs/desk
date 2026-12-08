import type { MarketRef } from "@/model";
import type { AnyWidgetModule } from "@/widgets/types";
import fills from "@/widgets/fills";
import openOrders from "@/widgets/open-orders";
import positions from "@/widgets/positions";
import { Panel } from "@/pages/portfolio/Panel";

/** Market-less widgets ignore the market prop (the board passes undefined too). */
const NO_MARKET = undefined as unknown as MarketRef;

/** Positions (perps + Jupiter predictions), open orders and fills, straight from the board widgets. */
export function ActivitySections() {
  return (
    <>
      <WidgetPanel title="Positions · perps & predictions" module={positions} />
      <div className="grid grid-cols-1 gap-3 xl:grid-cols-2">
        <WidgetPanel title="Open orders" module={openOrders} />
        <WidgetPanel title="Fills · realized PnL" module={fills} />
      </div>
    </>
  );
}

function WidgetPanel({ title, module }: { title: string; module: AnyWidgetModule }) {
  return (
    <Panel title={title}>
      <div className="min-h-40">
        <module.View id={`portfolio-${module.type}`} config={module.defaultConfig} market={NO_MARKET} />
      </div>
    </Panel>
  );
}
