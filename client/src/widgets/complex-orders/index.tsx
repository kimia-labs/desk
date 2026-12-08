import { WidgetEmpty } from "@/board/WidgetStates";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { Market, MarketRef } from "@/model";
import { findMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { BracketForm } from "./BracketForm";
import { OcoExitForm } from "./OcoExitForm";

type Config = { market?: MarketRef };

const PERPS_ONLY = "Perps only";

function ComplexOrders({ id, market }: { id: string; market: Market }) {
  return (
    <Tabs defaultValue="bracket" className="h-full overflow-auto p-3 text-[12px]">
      <TabsList className="w-full">
        <TabsTrigger value="bracket">Bracket</TabsTrigger>
        <TabsTrigger value="oco-exit">OCO exit (TP/SL)</TabsTrigger>
      </TabsList>
      <TabsContent value="bracket">
        <BracketForm id={id} market={market} />
      </TabsContent>
      <TabsContent value="oco-exit">
        <OcoExitForm id={id} market={market} />
      </TabsContent>
    </Tabs>
  );
}

const complexOrders: WidgetModule<Config> = {
  type: "complex-orders",
  title: "Complex orders",
  group: "Place trades",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" ? true : PERPS_ONLY),
  defaultConfig: { market: { symbol: "SOL", venue: "pacifica" } },
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 9 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Bracket: entry with TP + SL in one order. OCO exit: TP + SL on an open position.</p>,
  View: ({ id, market }) => {
    const resolved = market.venue === "merged" ? undefined : findMarket(market);
    if (!resolved) return <WidgetEmpty message="Pick a single-venue market to trade." />;
    if (resolved.kind !== "perp") return <WidgetEmpty message={PERPS_ONLY} />;
    return <ComplexOrders id={id} market={resolved} />;
  },
};

export default complexOrders;
