import { isToken } from "@/lib/venueSpot";
import { useState } from "react";
import { Checkbox } from "@/components/ui/checkbox";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { VenueLogo } from "@/components/market";
import { formatNumber } from "@/lib/format";
import { VENUE_LABEL, type Market, type MarketRef, type Venue } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { resolveMarkets } from "@/store/market";
import { useUi } from "@/store/ui";
import type { WidgetModule } from "@/widgets/types";
import { SPOT_HAS_NO_BOOK, groupLevels, last, mirrorBook, withTotals, type Row } from "./book";
import { Ladder, bookPriceFormatter, sizeDecimals } from "./Ladder";
import { useBookLevels } from "./useBookLevels";
import { useWidgetLink } from "@/store/boards";

type Depth = 10 | 20 | 50;
type Grouping = 1 | 2 | 5 | 10;
type ViewMode = "ladder" | "depth";
type Outcome = "yes" | "no";

export type OrderbookConfig = {
  market: MarketRef;
  depth: Depth;
  grouping: Grouping;
  view: ViewMode;
  mergedVenues: Venue[];
};

/** Venues desk-server merges; Hyperliquid's book comes straight to the device. */
const PERP_VENUES: Venue[] = ["pacifica", "phoenix"];
const DEPTHS: Depth[] = [10, 20, 50];
const GROUPINGS: Grouping[] = [1, 2, 5, 10];

function View({ id, config, market }: { id: string; config: OrderbookConfig; market: MarketRef }) {
  const [outcome, setOutcome] = useState<Outcome>("yes");
  const merged = market.venue === "merged";
  const markets = resolveMarkets(market).filter((m) => !merged || config.mergedVenues.includes(m.venue));

  if (!markets.length) {
    return <WidgetEmpty message={merged ? "No venues selected. Pick venues in settings." : "Market not found."} />;
  }
  if (isToken(markets[0])) return <WidgetEmpty message={SPOT_HAS_NO_BOOK} />;
  const isPrediction = markets[0].kind === "prediction";

  return (
    <FeedGate venues={markets.map((m) => m.venue)}>
      <div className="flex h-full flex-col">
        {isPrediction && (
          <Tabs value={outcome} onValueChange={(v) => setOutcome(v as Outcome)} className="px-3 pt-2">
            <TabsList className="h-7">
              <TabsTrigger value="yes" className="text-[12px]">
                Yes
              </TabsTrigger>
              <TabsTrigger value="no" className="text-[12px]">
                No
              </TabsTrigger>
            </TabsList>
          </Tabs>
        )}
        <BookBody id={id} config={config} markets={markets} merged={merged} outcome={isPrediction ? outcome : undefined} />
      </div>
    </FeedGate>
  );
}

type BodyProps = { id: string; config: OrderbookConfig; markets: Market[]; merged: boolean; outcome?: Outcome };

function BookBody({ id, config, markets, merged, outcome }: BodyProps) {
  const link = useWidgetLink(id);
  const first = markets[0];
  const raw = useBookLevels(markets, merged, config.depth);
  const book = outcome === "no" ? mirrorBook(raw) : raw;
  // merged venues can quote on different ticks: bucket on the coarsest so their levels line up
  const step = Math.max(...markets.map((m) => m.tick)) * config.grouping;
  const bids = withTotals(groupLevels(book.bids, step, false).slice(0, config.depth));
  const asks = withTotals(groupLevels(book.asks, step, true).slice(0, config.depth));

  if (!bids.length && !asks.length) return <WidgetEmpty message="No orders on the book." />;

  const fmt = bookPriceFormatter(first);
  const decimals = sizeDecimals(first);
  const pick = (row: Row) =>
    useUi.getState().sendTicketIntent({
      link,
      market: { symbol: first.symbol, venue: row.venue },
      price: row.price,
      side: outcome,
    });

  if (config.view === "depth") return <DepthChart bids={bids} asks={asks} fmt={fmt} />;
  return <Ladder key={`${merged}:${first.id}:${step}:${outcome}`} bids={bids} asks={asks} merged={merged} fmt={fmt} fmtSize={(n) => formatNumber(n, decimals)} onPick={pick} />;
}

function DepthChart({ bids, asks, fmt }: { bids: Row[]; asks: Row[]; fmt: (p: number) => string }) {
  const max = Math.max(last(bids)?.total ?? 0, last(asks)?.total ?? 0);
  const lo = last(bids)?.price ?? asks[0].price;
  const hi = last(asks)?.price ?? bids[0].price;
  const x = (p: number) => ((p - lo) / (hi - lo || 1)) * 100;
  const y = (t: number) => 100 - (t / max) * 95;
  const path = (rows: Row[]) =>
    rows.length ? `M${x(rows[0].price)},100${rows.map((r) => ` H${x(r.price)} V${y(r.total)}`).join("")} V100 Z` : "";
  const mid = bids[0] && asks[0] ? (bids[0].price + asks[0].price) / 2 : (bids[0] ?? asks[0]).price;

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2 p-3">
      <svg
        role="img"
        aria-label={`Depth chart, bids down to ${fmt(lo)}, asks up to ${fmt(hi)}`}
        viewBox="0 0 100 100"
        preserveAspectRatio="none"
        className="min-h-0 w-full flex-1"
      >
        <path d={path(bids)} className="fill-pos/15 stroke-pos" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
        <path d={path(asks)} className="fill-neg/15 stroke-neg" strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
      </svg>
      <div className="flex justify-between tabular-nums text-[11px] text-muted-foreground">
        <span>Bids {fmt(lo)}</span>
        <span className="text-foreground">{fmt(mid)}</span>
        <span>{fmt(hi)} Asks</span>
      </div>
    </div>
  );
}

function Settings({ config, onChange }: { config: OrderbookConfig; onChange: (c: OrderbookConfig) => void }) {
  const set = (patch: Partial<OrderbookConfig>) => onChange({ ...config, ...patch });
  const toggleVenue = (venue: Venue, on: boolean) =>
    set({ mergedVenues: on ? [...config.mergedVenues, venue] : config.mergedVenues.filter((v) => v !== venue) });

  return (
    <div className="flex flex-col gap-3 text-[12px]">
      <div className="flex items-center justify-between">
        <span className="text-muted-foreground">View</span>
        <ToggleGroup
          type="single"
          size="sm"
          variant="outline"
          value={config.view}
          onValueChange={(v) => v && set({ view: v as ViewMode })}
        >
          <ToggleGroupItem value="ladder">Ladder</ToggleGroupItem>
          <ToggleGroupItem value="depth">Depth</ToggleGroupItem>
        </ToggleGroup>
      </div>
      <div className="flex items-center justify-between">
        <span id="ob-depth" className="text-muted-foreground">
          Depth
        </span>
        <Select value={String(config.depth)} onValueChange={(v) => set({ depth: Number(v) as Depth })}>
          <SelectTrigger size="sm" aria-labelledby="ob-depth">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {DEPTHS.map((d) => (
              <SelectItem key={d} value={String(d)}>
                {d} levels
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="flex items-center justify-between">
        <span id="ob-grouping" className="text-muted-foreground">
          Grouping
        </span>
        <Select value={String(config.grouping)} onValueChange={(v) => set({ grouping: Number(v) as Grouping })}>
          <SelectTrigger size="sm" aria-labelledby="ob-grouping">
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
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-muted-foreground">Merged venues</legend>
        {PERP_VENUES.map((venue) => (
          <div key={venue} className="flex items-center gap-2">
            <Checkbox
              id={`ob-venue-${venue}`}
              checked={config.mergedVenues.includes(venue)}
              onCheckedChange={(on) => toggleVenue(venue, on === true)}
            />
            <Label htmlFor={`ob-venue-${venue}`} className="flex items-center gap-1.5 text-[12px] font-normal">
              <VenueLogo venue={venue} size={12} /> {VENUE_LABEL[venue]}
            </Label>
          </div>
        ))}
      </fieldset>
    </div>
  );
}

const orderbook: WidgetModule<OrderbookConfig> = {
  type: "orderbook",
  title: "Orderbook",
  defaultConfig: {
    market: { symbol: "SOL", venue: "phoenix" },
    depth: 20,
    grouping: 1,
    view: "ladder",
    mergedVenues: PERP_VENUES,
  },
  defaultSize: { w: 4, h: 12 },
  minSize: { w: 3, h: 8 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  allowsMerged: true,
  supports: () => true,
};

export default orderbook;
