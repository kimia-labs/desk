import { useCallback, useEffect, useState } from "react";
import { Badge } from "@/components/ui/badge";
import type { CalendarEvent, CalendarKind } from "@/model";
import { WidgetEmpty, WidgetError, WidgetLoading } from "@/board/WidgetStates";
import { source, toErrorDto } from "@/data/source";
import type { WidgetModule } from "@/widgets/types";

const DAYS = 14;
const POLL_MS = 5 * 60_000;
const KIND_LABEL: Record<CalendarKind, string> = { earnings: "Earnings", market_hours: "Market hours", resolution: "Resolution" };

// date-only kinds are stamped 00:00 UTC; render in UTC so they don't slip a day
const dateOnly = (e: CalendarEvent) => e.kind !== "resolution";
const dayLabel = (e: CalendarEvent) =>
  new Date(e.at).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric", timeZone: dateOnly(e) ? "UTC" : undefined });
const timeLabel = (e: CalendarEvent) => (dateOnly(e) ? "All day" : new Date(e.at).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" }));

function View() {
  const [events, setEvents] = useState<CalendarEvent[]>();
  const [error, setError] = useState<string>();

  const load = useCallback(() => {
    const now = Date.now();
    source
      .calendar(now, now + DAYS * 86_400_000)
      .then((e) => {
        setEvents(e);
        setError(undefined);
      })
      .catch((e) => setError(toErrorDto(e).message));
  }, []);

  useEffect(() => {
    load();
    const t = setInterval(load, POLL_MS);
    return () => clearInterval(t);
  }, [load]);

  if (error && !events) return <WidgetError message={`Calendar unavailable: ${error}`} onRetry={load} />;
  if (!events) return <WidgetLoading />;
  if (events.length === 0) return <WidgetEmpty message={`Nothing scheduled in the next ${DAYS} days.`} />;

  const days = new Map<string, CalendarEvent[]>();
  for (const e of events) days.set(dayLabel(e), [...(days.get(dayLabel(e)) ?? []), e]);
  return (
    <div className="h-full overflow-y-auto py-1 text-[12px]">
      {[...days].map(([day, items]) => (
        <section key={day}>
          <h4 className="sticky top-0 bg-panel px-3 pt-2 pb-1 text-[11px] font-medium text-muted-foreground">{day}</h4>
          <ul>
            {items.map((e) => (
              <li key={e.id} className="flex items-start gap-2 px-3 py-1.5">
                <span className="w-14 shrink-0 tabular-nums text-[11px] text-muted-foreground">{timeLabel(e)}</span>
                <span className="flex min-w-0 flex-1 flex-col gap-1">
                  <span className="line-clamp-2 leading-snug">{e.title}</span>
                  <span className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                    <Badge variant="secondary" className="text-[11px]">
                      {KIND_LABEL[e.kind]}
                    </Badge>
                    {e.symbols.map((s) => (
                      <span key={s} className="rounded-sm bg-panel-2 px-1 text-foreground">
                        {s}
                      </span>
                    ))}
                    <span>{e.source}</span>
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

const calendar: WidgetModule<Record<string, never>> = {
  type: "calendar",
  title: "Calendar",
  defaultConfig: {},
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings: () => <p className="text-[12px] text-muted-foreground">Earnings, market hours and prediction resolutions, next {DAYS} days.</p>,
  View,
  group: "Market data",
  usesMarket: false,
};

export default calendar;
