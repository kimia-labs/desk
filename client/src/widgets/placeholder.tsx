import { WidgetEmpty } from "@/board/WidgetStates";
import type { MarketRef } from "@/model";
import type { WidgetModule } from "@/widgets/types";

type Spec = Pick<WidgetModule<unknown>, "type" | "title" | "group" | "dataBy"> & { issue: number; spot?: true };

/** Stand-in until the widget's slice (`issue`) replaces this module; `spot` widgets follow a spot token. */
export function placeholder({ issue, spot, ...meta }: Spec): WidgetModule<{ market?: MarketRef }> {
  return {
    ...meta,
    placeholder: true,
    usesMarket: spot === true,
    marketKind: spot && "spot",
    defaultConfig: {},
    defaultSize: { w: 4, h: 10 },
    minSize: { w: 3, h: 6 },
    Settings: () => <p className="text-[12px] text-muted-foreground">Nothing to set yet.</p>,
    View: () => <WidgetEmpty message={`Coming soon (#${issue}).`} />,
  };
}
