import { iconOf, isVenueSpot } from "@/lib/venueSpot";
import { useRef, useState } from "react";
import { IconChartLine, IconList, IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { CoinIcon, FlashNumber, VenueLogo } from "@/components/market";
import { cn } from "@/lib/utils";
import { formatCents, formatNumber } from "@/lib/format";
import type { Market, MarketRef, Venue } from "@/model";
import { MarketPicker } from "@/board/marketPicker/MarketPicker";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useBoards, useWidgetLink } from "@/store/boards";
import { useResolvedMarket } from "@/board/marketPicker/useResolvedMarket";
import { useMarket } from "@/store/market";
import { tickerSub, useSubs } from "@/data/connect";
import { ChangeWithArrow } from "@/widgets/ChangeWithArrow";
import type { WidgetModule } from "@/widgets/types";
import { Compare } from "./Compare";

type Tab = "perps" | "spot" | "predictions";
/** `spot` is absent in boards saved before spot tokens. */
export type WatchlistConfig = { perps: MarketRef[]; spot?: MarketRef[]; predictions: MarketRef[]; tab: Tab; view?: "list" | "compare" };

const TABS: { value: Tab; label: string; kind: Market["kind"] }[] = [
  { value: "perps", label: "Perps", kind: "perp" },
  { value: "spot", label: "Spot", kind: "spot" },
  { value: "predictions", label: "Predictions", kind: "prediction" },
];
const same = (a: MarketRef, b?: MarketRef) => !!b && a.symbol === b.symbol && a.venue === b.venue;

function View({ id, config }: { id: string; config: WatchlistConfig }) {
  const link = useWidgetLink(id);
  const linked = useBoards((s) => (link === "none" ? undefined : s.linkGroups[link]));
  const [localPick, setLocalPick] = useState<MarketRef>();
  const dragFrom = useRef<number | null>(null);
  const addButton = useRef<HTMLButtonElement>(null);

  const tab = config.tab;
  const refs = config[tab] ?? [];
  const tabInfo = TABS.find((t) => t.value === tab)!;
  const selected = link === "none" ? localPick : linked;
  const save = (patch: Partial<WatchlistConfig>) => useBoards.getState().updateWidget(id, { config: { ...config, ...patch } });
  const setRefs = (next: MarketRef[]) => save({ [tab]: next });

  const add = (ref: MarketRef) => {
    if (!refs.some((r) => same(r, ref))) setRefs([...refs, ref]);
  };
  const select = (ref: MarketRef) => {
    if (link === "none") setLocalPick(ref);
    else useBoards.getState().setLinkMarket(link, ref);
  };
  const move = (to: number) => {
    const from = dragFrom.current;
    dragFrom.current = null;
    if (from === null || from === to) return;
    const next = [...refs];
    next.splice(to, 0, ...next.splice(from, 1));
    setRefs(next);
  };
  const supports = (m: Market) => {
    if (m.kind !== tabInfo.kind) return `${TABS.find((t) => t.kind === m.kind)?.label} tab`;
    return refs.some((r) => same(r, m)) ? "Already added" : true;
  };

  const venues = [...new Set(refs.map((r) => r.venue as Venue))];

  return (
    <div className="flex h-full flex-col">
      <div className="flex shrink-0 items-center justify-between gap-2 px-3 pt-2">
        <Tabs value={tab} onValueChange={(v) => save({ tab: v as Tab })}>
          <TabsList className="h-7">
            {TABS.map((t) => (
              <TabsTrigger key={t.value} value={t.value} className="text-[12px]">
                {t.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <div className="flex items-center gap-1">
          {tab === "perps" && (
            <ToggleGroup type="single" size="sm" spacing={0} value={config.view ?? "list"} onValueChange={(v) => v && save({ view: v as WatchlistConfig["view"] })} aria-label="View">
              <ToggleGroupItem value="list" aria-label="List" title="List" className="h-6 min-w-0 px-1.5">
                <IconList aria-hidden />
              </ToggleGroupItem>
              <ToggleGroupItem value="compare" aria-label="Compare" title="Compare" className="h-6 min-w-0 px-1.5">
                <IconChartLine aria-hidden />
              </ToggleGroupItem>
            </ToggleGroup>
          )}
          <MarketPicker onSelect={add} supports={supports}>
            <Button ref={addButton} variant="ghost" size="icon-xs" aria-label="Add market to watchlist">
              <IconPlus aria-hidden />
            </Button>
          </MarketPicker>
        </div>
      </div>

      {refs.length === 0 ? (
        <WidgetEmpty
          message={`No ${tabInfo.label.toLowerCase()} in this watchlist.`}
          action={{ label: "Add market", onClick: () => addButton.current?.click() }}
        />
      ) : tab === "perps" && config.view === "compare" ? (
        <div className="min-h-0 flex-1">
          <FeedGate venues={venues}>
            <Compare refs={refs} />
          </FeedGate>
        </div>
      ) : (
        <FeedGate venues={venues}>
          <ul className="min-h-0 flex-1 overflow-y-auto py-1">
            {refs.map((ref, i) => (
              <WatchRow
                key={`${ref.venue}:${ref.symbol}`}
                ref_={ref}
                active={same(ref, selected)}
                onSelect={() => select(ref)}
                onRemove={() => setRefs(refs.filter((_, j) => j !== i))}
                onDragStart={() => (dragFrom.current = i)}
                onDrop={() => move(i)}
              />
            ))}
          </ul>
        </FeedGate>
      )}
    </div>
  );
}

type RowProps = {
  ref_: MarketRef;
  active: boolean;
  onSelect: () => void;
  onRemove: () => void;
  onDragStart: () => void;
  onDrop: () => void;
};

function WatchRow({ ref_, active, onSelect, onRemove, onDragStart, onDrop }: RowProps) {
  const market = useResolvedMarket(ref_);
  useSubs(market ? [tickerSub(market)] : []);
  const ticker = useMarket((s) => (market ? s.tickers[market.id] : undefined));
  if (!market) return null;
  const isPrediction = market.kind === "prediction";
  const label = market.kind === "perp" ? market.symbol : market.name;

  return (
    <li
      draggable
      onDragStart={onDragStart}
      onDragOver={(e) => e.preventDefault()}
      onDrop={onDrop}
      className={cn("group relative", active && "bg-panel-2")}
    >
      <button
        type="button"
        onClick={onSelect}
        aria-pressed={active}
        className="flex h-[var(--row-h)] w-full items-center gap-2 px-3 text-left text-[12px] hover:bg-panel-2"
      >
        {isPrediction ? <VenueLogo venue={market.venue} size={16} /> : <CoinIcon {...(isVenueSpot(market) ? iconOf(market) : { symbol: label, src: market.image })} size={18} />}
        <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
        {!isPrediction && <VenueLogo venue={market.venue} size={12} />}
        {ticker ? (
          <>
            <FlashNumber value={ticker.last} className="w-20 text-right tabular-nums">
              {isPrediction ? formatCents(ticker.last) : formatNumber(ticker.last, market.decimals)}
            </FlashNumber>
            <ChangeWithArrow value={ticker.change24h} className="w-20" />
          </>
        ) : (
          <span className="w-42 text-right tabular-nums text-faint">—</span>
        )}
      </button>
      <button
        type="button"
        aria-label={`Remove ${label}`}
        onClick={onRemove}
        className="absolute top-1/2 right-1 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded-md bg-panel-2 text-muted-foreground pointer-events-none opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 hover:text-foreground focus-visible:pointer-events-auto focus-visible:opacity-100"
      >
        <IconX className="h-3.5 w-3.5" aria-hidden />
      </button>
    </li>
  );
}

function Settings() {
  return <p className="text-[12px] text-muted-foreground">Add markets with ＋, drag rows to reorder, hover a row to remove it. Compare shows your perps on one chart.</p>;
}

const DEFAULT_CONFIG: WatchlistConfig = {
  perps: [
    { symbol: "SOL", venue: "phoenix" },
    { symbol: "BTC", venue: "pacifica" },
    { symbol: "ETH", venue: "phoenix" },
    { symbol: "HYPE", venue: "pacifica" },
  ],
  // prediction ids differ per source; empty tab prompts "Add market"
  predictions: [],
  tab: "perps",
};

const watchlist: WidgetModule<WatchlistConfig> = {
  type: "watchlist",
  title: "Watchlist",
  defaultConfig: DEFAULT_CONFIG,
  defaultSize: { w: 3, h: 10 },
  minSize: { w: 2, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: false,
};

export default watchlist;
