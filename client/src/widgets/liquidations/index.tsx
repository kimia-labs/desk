import type { MarketRef } from "@/model";
import { WidgetEmpty } from "@/board/WidgetStates";
import { Tape } from "@/widgets/trades";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };

// only Pacifica flags liquidation prints (trades `tc`)
function View({ market }: { config: Config; market: MarketRef }) {
  if (market.venue !== "pacifica") return <WidgetEmpty message="Liquidations not supported for this venue." />;
  return <Tape market={market} pick="liquidations" empty="No liquidations since opened." />;
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Liquidation prints for the linked market. Pacifica only.</p>;
}

const liquidations: WidgetModule<Config> = {
  type: "liquidations",
  title: "Liquidations feed",
  defaultConfig: {},
  defaultSize: { w: 3, h: 8 },
  minSize: { w: 2, h: 5 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  supports: (m) => (m.venue === "pacifica" ? true : "Not supported for this venue"),
};

export default liquidations;
