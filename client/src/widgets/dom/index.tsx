import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { MarketRef } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { findMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { DEFAULT_DOM_CONFIG, GROUPINGS, withDefaults, type DomConfig, type Grouping } from "./config";
import { Dom } from "./Dom";

export type { DomConfig } from "./config";

function View({ id, config, market: ref }: { id: string; config: DomConfig; market: MarketRef }) {
  if (ref.venue === "merged") return <WidgetEmpty message="Pick a single-venue market." />;
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  if (market.kind !== "perp") return <WidgetEmpty message="Perps only." />;
  return (
    <FeedGate venues={[market.venue]}>
      {/* keyed: a new market starts a fresh traded-volume session */}
      <Dom key={market.id} id={id} config={withDefaults(config)} market={market} />
    </FeedGate>
  );
}

function Settings({ config, onChange }: { config: DomConfig; onChange: (c: DomConfig) => void }) {
  return (
    <div className="flex items-center justify-between text-[12px]">
      <span id="dom-grouping" className="text-muted-foreground">
        Grouping
      </span>
      <Select value={String(config.grouping)} onValueChange={(v) => onChange({ ...config, grouping: Number(v) as Grouping })}>
        <SelectTrigger size="sm" aria-labelledby="dom-grouping">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {GROUPINGS.map((g) => (
            <SelectItem key={g} value={String(g)}>
              {g}× tick
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

const dom: WidgetModule<DomConfig> = {
  type: "dom",
  title: "DOM",
  defaultConfig: DEFAULT_DOM_CONFIG,
  defaultSize: { w: 4, h: 18 },
  minSize: { w: 3, h: 8 },
  Settings,
  View,
  group: "Place trades",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" ? true : "Perps only"),
  marketKind: "perp",
};

export default dom;
