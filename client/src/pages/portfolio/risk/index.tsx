import { CoinGeckoCredit } from "@/components/CoinGecko";
import { Panel } from "@/pages/portfolio/Panel";
import { RiskOverview } from "@/widgets/risk-overview";

export function RiskSection() {
  return (
    <Panel title="Risk" aside={<CoinGeckoCredit />}>
      <RiskOverview />
    </Panel>
  );
}
