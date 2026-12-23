import { Panel } from "@/pages/portfolio/Panel";
import { LpPositions, NOT_READ } from "@/widgets/lp-positions";

export function LpSection() {
  return (
    <Panel title="LP positions" aside={<span className="text-[10px] text-faint">{NOT_READ}</span>}>
      <div className="min-h-24 overflow-auto py-2">
        <LpPositions />
      </div>
    </Panel>
  );
}
