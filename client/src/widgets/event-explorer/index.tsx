import { useState } from "react";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { formatCompactUsd, formatCountdown } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import type { MarketRef, PredictionEvent } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useBoards, useWidgetLink } from "@/store/boards";
import { findMarket, marketById, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

const ALL = "all";

function View({ id }: { id: string }) {
  const link = useWidgetLink(id);
  const linked = useBoards((s) => (link === "none" ? undefined : s.linkGroups[link]));
  const events = useMarket((s) => s.events);
  const now = useNow();
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState(ALL);
  const [localPick, setLocalPick] = useState<MarketRef>();

  const picked = link === "none" ? localPick : linked;
  const selectedEvent = picked && findMarket(picked)?.eventId;
  const categories = [...new Set(events.map((e) => e.category))].sort();
  const q = query.trim().toLowerCase();
  const shown = events.filter(
    (e) => (category === ALL || e.category === category) && (!q || e.title.toLowerCase().includes(q) || e.outcomes.some((o) => o.label.toLowerCase().includes(q))),
  );

  // first outcome drives the link group; event card shows the whole event
  const select = (e: PredictionEvent) => {
    const market = marketById(e.outcomes[0]?.marketId ?? "");
    if (!market) return;
    const ref: MarketRef = { symbol: market.symbol, venue: market.venue };
    if (link === "none") setLocalPick(ref);
    else useBoards.getState().setLinkMarket(link, ref);
  };

  return (
    <FeedGate venues={["jupiter_predict"]}>
      <div className="flex h-full flex-col">
        <div className="flex shrink-0 gap-2 px-3 pt-2">
          <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search events" aria-label="Search events" className="h-7 text-[12px]" />
          <Select value={category} onValueChange={setCategory}>
            <SelectTrigger size="sm" className="h-7 w-32 text-[12px]" aria-label="Category">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ALL}>All</SelectItem>
              {categories.map((c) => (
                <SelectItem key={c} value={c}>
                  {c}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {shown.length === 0 ? (
          <WidgetEmpty message={events.length ? "No events match." : "No prediction events."} />
        ) : (
          <ul className="min-h-0 flex-1 overflow-y-auto py-1">
            {shown.map((e) => (
              <li key={e.id}>
                <button
                  type="button"
                  onClick={() => select(e)}
                  aria-pressed={e.id === selectedEvent}
                  className={cn("flex w-full flex-col gap-1 px-3 py-2 text-left hover:bg-panel-2", e.id === selectedEvent && "bg-panel-2")}
                >
                  <span className="line-clamp-2 text-[12px] leading-snug font-medium">{e.title}</span>
                  <span className="flex items-center gap-2 text-[11px] text-muted-foreground">
                    <span>{e.category}</span>
                    <span>{e.outcomes.length} outcomes</span>
                    <span>
                      Vol <span className="tabular-nums text-foreground">{formatCompactUsd(e.volumeUsd)}</span>
                    </span>
                    <span className="ml-auto tabular-nums">{formatCountdown(e.endsAt, now)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </FeedGate>
  );
}

const eventExplorer: WidgetModule<Record<string, never>> = {
  type: "event-explorer",
  title: "Event explorer",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Click an event to show it in linked widgets.</p>,
  View,
  group: "Market data",
  usesMarket: false,
};

export default eventExplorer;
