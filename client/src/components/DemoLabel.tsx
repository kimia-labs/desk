import { isDemo } from "@/lib/boot";
import { useSettings } from "@/store/settings";

/** Always on screen while the app runs on made-up data. */
export function DemoLabel() {
  const dataSource = useSettings((s) => s.dataSource);
  if (!isDemo(dataSource)) return null;
  return (
    <span role="status" title="Prices, balances and orders are not real. Change it in Settings, Advanced." className="shrink-0 rounded-md bg-warn/15 px-2 py-1 text-[12px] font-medium whitespace-nowrap text-warn">
      Demo data
    </span>
  );
}
