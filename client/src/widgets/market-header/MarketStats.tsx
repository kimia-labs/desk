import type { ReactNode } from "react";
import { FlashNumber } from "@/components/market";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { formatCents, formatCompactUsd, formatCountdown, formatNumber, formatPct, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import type { Market, Ticker } from "@/model";
import { useMarket } from "@/store/market";
import { ChangeWithArrow } from "@/widgets/ChangeWithArrow";

/** `header`: the market-header widget's large divided stat blocks. `strip`: one compact legend-style line. */
export type StatsVariant = "header" | "strip";

const HOURS_PER_YEAR = 24 * 365;
/** fixed-width slot for short live stats ("$1.23B", "3h 12m") so neighbours don't shift */
const SHORT_STAT = "inline-block min-w-[7ch] font-mono";

const VARIANT = {
  header: {
    root: "gap-6 *:h-10 *:justify-center *:border-l *:border-line *:pl-6",
    stat: "flex-col gap-1",
    label: "text-[12px]",
    value: "text-[15px] font-medium",
  },
  strip: { root: "flex-wrap gap-x-3 gap-y-0.5", stat: "pointer-events-auto items-baseline gap-1", label: "", value: "font-medium" },
} as const;

export function formatTickerPrice(market: Market, value: number) {
  return market.kind === "prediction" ? formatCents(value) : formatUsd(value, market.decimals);
}

/** Last price (flashes on change); predictions add the implied Yes %. */
export function LastPrice({ market, ticker, className }: { market: Market; ticker: Ticker; className?: string }) {
  return (
    <span className="inline-flex shrink-0 items-baseline gap-2">
      <FlashNumber value={ticker.last} className={className}>
        {formatTickerPrice(market, ticker.last)}
      </FlashNumber>
      {market.kind === "prediction" ? (
        <span className="inline-block min-w-[7ch] font-medium text-muted-foreground">{formatNumber(ticker.last * 100, 0)}% Yes</span>
      ) : null}
    </span>
  );
}

/** 24h change, high/low, volume, OI, then funding + next payment (perps) or "Ends in" (predictions). */
export function MarketStats({ market, ticker, variant }: { market: Market; ticker: Ticker; variant: StatsVariant }) {
  const price = (value?: number) => (value === undefined ? "—" : formatTickerPrice(market, value));
  return (
    <div className={cn("flex items-center whitespace-nowrap", VARIANT[variant].root)}>
      <Stat variant={variant} label="Change 24h" short="24h">
        <ChangeWithArrow value={ticker.change24h} className="min-w-[9ch] justify-start" />
      </Stat>
      <Stat variant={variant} label="24H High / Low" short="H/L">
        <span className="inline-block min-w-[19ch] font-mono">
          {price(ticker.high24h)} / {price(ticker.low24h)}
        </span>
      </Stat>
      <Stat variant={variant} label="Volume 24h" short="Vol">
        <span className={SHORT_STAT}>{ticker.volume24h === undefined ? "—" : formatCompactUsd(ticker.volume24h)}</span>
      </Stat>
      {ticker.openInterestUsd !== undefined && (
        <Stat variant={variant} label="Open interest" short="OI">
          <span className={SHORT_STAT}>{formatCompactUsd(ticker.openInterestUsd)}</span>
        </Stat>
      )}
      {market.kind === "prediction" ? (
        <EndsIn market={market} variant={variant} />
      ) : (
        <>
          <Stat variant={variant} label="Est. Funding APR (L/S)" short="Fund">
            <span className="inline-block min-w-[17ch] font-mono">
              {formatApr(ticker.fundingLong)} / {formatApr(ticker.fundingShort)}
            </span>
          </Stat>
          <Stat variant={variant} label="Next funding payment" short="in">
            <Countdown until={nextHourAt} />
          </Stat>
        </>
      )}
    </div>
  );
}

function formatApr(hourly = 0) {
  return formatPct(hourly * HOURS_PER_YEAR);
}

/** Funding pays at the top of each hour (local clock). */
function nextHourAt(now: number) {
  const next = new Date(now);
  next.setMinutes(60, 0, 0);
  return next.getTime();
}

function EndsIn({ market, variant }: { market: Market; variant: StatsVariant }) {
  const endsAt = useMarket((s) => s.events.find((e) => e.id === market.eventId)?.endsAt);
  if (endsAt === undefined) return null;
  return (
    <Stat variant={variant} label="Ends in" short="Ends">
      <Countdown until={() => endsAt} />
    </Stat>
  );
}

/** The only per-second re-render in the stats, so it stays a leaf. */
function Countdown({ until }: { until: (now: number) => number }) {
  const now = useNow();
  return <span className={SHORT_STAT}>{formatCountdown(until(now), now)}</span>;
}

function Stat({ variant, label, short, children }: { variant: StatsVariant; label: string; short: string; children: ReactNode }) {
  const v = VARIANT[variant];
  const body = (
    <div className={cn("flex shrink-0", v.stat)}>
      <span className={cn("text-muted-foreground", v.label)}>{variant === "strip" ? short : label}</span>
      <span className={v.value}>{children}</span>
    </div>
  );
  if (variant === "header") return body;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{body}</TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}
