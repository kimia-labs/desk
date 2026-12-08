import { useEffect, useMemo, useRef, useState } from "react";
import { VenueLogo } from "@/components/market";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { WalletGate, WidgetEmpty } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import { formatNumber, formatSignedUsd, formatTimeAgo } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Fill, type Venue } from "@/model";
import { useAccount } from "@/store/account";
import { VENUES, marketById } from "@/store/market";
import { Segmented } from "@/widgets/order-ticket/fields";
import type { WidgetModule } from "@/widgets/types";
import {
  MAX_ROWS,
  buildFeed,
  closedOrderEvents,
  fillEvents,
  placedEvents,
  type ActivityEvent,
  type ActivityFilter,
  type ActivityKind,
  type VenueFilter,
} from "./feed";

type Config = Record<string, never>;

// same shortcut as the Fills widget: only Pacifica has a fills source
const FILL_VENUES: Venue[] = ["pacifica"];
const FILLS_POLL_MS = 30_000;
const FILTERS: { value: ActivityFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "trades", label: "Trades" },
  { value: "orders", label: "Orders" },
];
const KIND_LABEL: Record<ActivityKind, string> = { trade: "Filled", placed: "Placed", closed: "Closed" };

/** Recent fills on FILL_VENUES, polled; errors keep the last good list. */
function useFills() {
  const [fills, setFills] = useState<Fill[]>([]);
  const [error, setError] = useState<string>();
  useEffect(() => {
    const load = () =>
      Promise.all(FILL_VENUES.map((v) => source.fills(v)))
        .then((all) => {
          setFills(all.flat());
          setError(undefined);
        })
        .catch((e) => setError(toErrorDto(e).message));
    void load();
    const timer = setInterval(load, FILLS_POLL_MS);
    return () => clearInterval(timer);
  }, []);
  return { fills, error };
}

/** Orders that left the book while this widget was open. */
function useClosedOrders() {
  const desk = useAccount((s) => s.desk);
  const previous = useRef(desk);
  const [closed, setClosed] = useState<ActivityEvent[]>([]);
  useEffect(() => {
    const prev = previous.current;
    previous.current = desk;
    if (!prev || !desk) return;
    const gone = closedOrderEvents(prev, desk, Date.now());
    if (gone.length > 0) setClosed((c) => [...gone, ...c].slice(0, MAX_ROWS));
  }, [desk]);
  return closed;
}

function Activity() {
  const now = useNow();
  const desk = useAccount((s) => s.desk);
  const { fills, error } = useFills();
  const closed = useClosedOrders();
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [venue, setVenue] = useState<VenueFilter>("all");

  const rows = useMemo(() => {
    const resting = desk?.venues.flatMap((v) => v.openOrders) ?? [];
    return buildFeed([...fillEvents(fills), ...placedEvents(resting), ...closed], filter, venue);
  }, [desk, fills, closed, filter, venue]);

  return (
    <div className="flex h-full flex-col gap-2 p-3 text-[12px]">
      <div className="flex items-center gap-2">
        <Segmented label="Show" value={filter} onChange={(v) => setFilter(v as ActivityFilter)} items={FILTERS} />
        <Select value={venue} onValueChange={(v) => setVenue(v as VenueFilter)}>
          <SelectTrigger size="sm" aria-label="Venue" className="w-36 shrink-0">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="all">All venues</SelectItem>
            {VENUES.map((v) => (
              <SelectItem key={v} value={v}>
                {VENUE_LABEL[v]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      {rows.length === 0 ? <WidgetEmpty message="No activity yet" /> : <ActivityList rows={rows} now={now} />}
      <p className="text-[11px] text-muted-foreground">
        {error ? `Fills unavailable: ${error}. ` : ""}Trades from {FILL_VENUES.map((v) => VENUE_LABEL[v]).join(", ")} only. Closed orders are tracked while this widget is open.
      </p>
    </div>
  );
}

function ActivityList({ rows, now }: { rows: ActivityEvent[]; now: number }) {
  return (
    <ul className="min-h-0 flex-1 overflow-auto">
      {rows.map((e) => (
        <ActivityRow key={e.id} event={e} now={now} />
      ))}
    </ul>
  );
}

function ActivityRow({ event: e, now }: { event: ActivityEvent; now: number }) {
  const market = marketById(`${e.venue}:${e.symbol}`);
  return (
    <li className="flex h-[var(--row-h)] items-center gap-2 px-1 whitespace-nowrap hover:bg-panel-2/50">
      <span className="w-8 font-mono text-muted-foreground tabular-nums" title={new Date(e.at).toLocaleString()}>
        {formatTimeAgo(e.at, now)}
      </span>
      <span className="w-14 text-muted-foreground">{KIND_LABEL[e.kind]}</span>
      <span className="inline-flex items-center gap-1.5 font-medium">
        <VenueLogo venue={e.venue} /> {market?.name ?? e.symbol}
      </span>
      <span className={cn("capitalize", e.side === "buy" ? "text-pos" : "text-neg")}>{e.side}</span>
      <span className="ml-auto font-mono tabular-nums">
        {formatNumber(e.size, e.size < 1 ? 4 : 2)}
        {e.price === undefined ? "" : ` @ ${formatNumber(e.price, market?.decimals ?? 2)}`}
      </span>
      {e.pnlUsd === undefined ? null : (
        <span className={cn("font-mono tabular-nums", e.pnlUsd >= 0 ? "text-pos" : "text-neg")}>{formatSignedUsd(e.pnlUsd)}</span>
      )}
    </li>
  );
}

const activity: WidgetModule<Config> = {
  type: "activity",
  title: "Activity",
  group: "Your activity",
  usesMarket: false,
  defaultConfig: {},
  defaultSize: { w: 6, h: 6 },
  minSize: { w: 4, h: 4 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Fills and order events across venues, newest first (last {MAX_ROWS}).</p>,
  View: () => (
    <WalletGate action="see your activity">
      <Activity />
    </WalletGate>
  ),
};

export default activity;
