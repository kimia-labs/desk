import { openExternal } from "@/lib/persist";
import { Panel } from "@/pages/portfolio/Panel";
import { RiskOverview } from "@/widgets/risk-overview";

const attribution = (
  <button type="button" onClick={() => void openExternal("https://www.coingecko.com/en/api")} className="text-[10px] text-faint hover:text-foreground">
    Data by CoinGecko
  </button>
);

export function RiskSection() {
  return (
    <Panel title="Risk" aside={attribution}>
      <RiskOverview />
    </Panel>
  );
}
