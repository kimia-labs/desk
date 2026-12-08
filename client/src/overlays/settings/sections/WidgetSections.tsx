import { IconInfoCircle, IconPointer } from "@tabler/icons-react";
import { Switch } from "@/components/ui/switch";
import { useUi } from "@/store/ui";
import { SettingRow } from "@/overlays/settings/SettingRow";

const PER_WIDGET_HINT = "Each widget keeps its own settings in its header ⚙ menu.";

function NoDefaults({ widget }: { widget: string }) {
  return <SettingRow icon={IconInfoCircle} title={`No ${widget} defaults yet`} description={PER_WIDGET_HINT} />;
}

export function ChartSection() {
  const isDesigner = useUi((s) => s.designerMode);
  return (
    <>
      <SettingRow icon={IconPointer} title="Designer mode" description="Click the chart to draw the ticket's order, drag its lines, then Buy/Sell (also the pointer button)">
        <Switch checked={isDesigner} onCheckedChange={(v) => useUi.getState().set({ designerMode: v })} aria-label="Designer mode" />
      </SettingRow>
      <NoDefaults widget="chart" />
    </>
  );
}

export const PositionsSection = () => <NoDefaults widget="positions" />;
export const OrdersSection = () => <NoDefaults widget="orders" />;
export const NewsSection = () => <NoDefaults widget="news" />;
