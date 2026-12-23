import { FeedGate, WalletGate, WidgetEmpty } from "@/board/WidgetStates";
import { OrdersTable } from "@/components/OrdersTable";
import { useAccount } from "@/store/account";
import { VENUES } from "@/store/market";
import { isOpenOrder } from "@/store/spotOrders";
import { SpotOrderRows, usePolledSpotOrders } from "@/widgets/order-ticket/spot/SpotOrders";
import type { WidgetModule } from "@/widgets/types";

function OpenOrders() {
  const desk = useAccount((s) => s.desk);
  const orders = desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const spot = usePolledSpotOrders().filter(isOpenOrder);
  if (orders.length + spot.length === 0) return <WidgetEmpty message="No open orders" />;
  return (
    <div className="flex h-full flex-col gap-3 overflow-auto p-3 text-[12px]">
      {orders.length > 0 && <OrdersTable orders={orders} />}
      <SpotOrderRows orders={spot} />
    </div>
  );
}

const openOrders: WidgetModule<Record<string, never>> = {
  type: "open-orders",
  title: "Open orders",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 8, h: 5 },
  minSize: { w: 4, h: 3 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Resting orders across all venues.</p>,
  View: () => (
    <WalletGate action="see open orders">
      <FeedGate venues={VENUES} partial>
        <OpenOrders />
      </FeedGate>
    </WalletGate>
  ),
};

export default openOrders;
