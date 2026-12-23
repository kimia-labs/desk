import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { VenueLogo } from "@/components/market";
import { cn } from "@/lib/utils";
import { formatCents, formatCompactUsd, formatCountdown, formatNumber } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import type { MarketRef, PredictionOutcome } from "@/model";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { useWidgetLink, type LinkColor } from "@/store/boards";
import { findMarket, marketById, useMarket } from "@/store/market";
import { useUi } from "@/store/ui";
import { tickerSub, useSubs } from "@/data/connect";
import type { WidgetModule } from "@/widgets/types";

export type EventCardConfig = { market?: MarketRef };

const UNSUPPORTED = "Event card shows prediction markets";

function View({ id, market }: { id: string; config: EventCardConfig; market: MarketRef }) {
  const link = useWidgetLink(id);
  const now = useNow();
  const selected = findMarket(market);
  const event = useMarket((s) => s.events.find((e) => e.id === selected?.eventId));

  if (!selected || selected.kind !== "prediction" || !event) return <WidgetEmpty message={`${UNSUPPORTED}.`} />;

  return (
    <FeedGate venues={["jupiter_predict"]}>
      <div className="flex h-full flex-col gap-3 overflow-y-auto p-4">
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2 text-[11px] text-muted-foreground">
            <Badge variant="secondary" className="text-[11px]">
              {event.category}
            </Badge>
            <span>
              Ends in <span className="tabular-nums text-foreground">{formatCountdown(event.endsAt, now)}</span>
            </span>
          </div>
          <h3 className="text-[15px] leading-snug font-medium">{event.title}</h3>
        </div>

        <ul className="flex flex-col gap-2">
          {event.outcomes.map((o) => (
            <OutcomeRow key={o.marketId} outcome={o} active={o.marketId === selected.id} link={link} />
          ))}
        </ul>

        <div className="mt-auto flex items-center justify-between gap-2 text-[11px] text-muted-foreground">
          <span>
            Vol <span className="tabular-nums text-foreground">{formatCompactUsd(event.volumeUsd)}</span>
          </span>
          <Badge variant="outline" className="gap-1 text-[11px] text-muted-foreground">
            <VenueLogo venue="jupiter_predict" size={12} />
            {event.source}
          </Badge>
        </div>
      </div>
    </FeedGate>
  );
}

function OutcomeRow({ outcome, active, link }: { outcome: PredictionOutcome; active: boolean; link: LinkColor }) {
  const yes = useMarket((s) => s.tickers[outcome.marketId]?.last);
  const market = marketById(outcome.marketId);
  useSubs(market ? [tickerSub(market)] : []);
  const ref: MarketRef = { symbol: market?.symbol ?? outcome.marketId.split(":")[1], venue: "jupiter_predict" };
  const buy = (side: "yes" | "no") => useUi.getState().sendTicketIntent({ link, market: ref, side });
  const pct = yes === undefined ? undefined : yes * 100;

  return (
    <li className={cn("flex flex-col gap-1.5 rounded-control p-2", active && "bg-panel-2")}>
      <div className="flex items-center justify-between gap-2 text-[12px]">
        <span className="truncate">{outcome.label}</span>
        <span className="tabular-nums">{pct === undefined ? "—" : `${formatNumber(pct, 0)}%`}</span>
      </div>
      <div
        role="progressbar"
        aria-label={`${outcome.label} probability`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct}
        className="h-1.5 overflow-hidden rounded-full bg-panel-2"
      >
        <div className="h-full rounded-full bg-up" style={{ width: `${pct ?? 0}%` }} />
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <Button
          size="xs"
          variant="ghost"
          aria-label={`Buy Yes on ${outcome.label}`}
          onClick={() => buy("yes")}
          className="bg-pos/10 text-pos hover:bg-pos/20 hover:text-pos"
        >
          Buy Yes {yes !== undefined && <span className="tabular-nums">{formatCents(yes)}</span>}
        </Button>
        <Button
          size="xs"
          variant="ghost"
          aria-label={`Buy No on ${outcome.label}`}
          onClick={() => buy("no")}
          className="bg-neg/10 text-neg hover:bg-neg/20 hover:text-neg"
        >
          Buy No {yes !== undefined && <span className="tabular-nums">{formatCents(1 - yes)}</span>}
        </Button>
      </div>
    </li>
  );
}

function Settings() {
  return <p className="text-[12px] text-muted-foreground">Pick an outcome market in the header to show its event.</p>;
}

const eventCard: WidgetModule<EventCardConfig> = {
  type: "event-card",
  title: "Event card",
  // no seed market: prediction ids differ per source; frame prompts to pick one
  defaultConfig: {},
  defaultSize: { w: 4, h: 8 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  supports: (m) => (m.kind === "prediction" ? true : UNSUPPORTED),
  marketKind: "prediction",
};

export default eventCard;
