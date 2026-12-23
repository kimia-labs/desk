import { isVenueSpot } from "@/lib/venueSpot";
import type { ReactNode } from "react";
import { FlashNumber } from "@/components/market";
import { formatCents, formatCompactUsd, formatCountdown, formatNumber, formatPct, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import type { Market, Ticker } from "@/model";
import { useMarket } from "@/store/market";
import { ChangeWithArrow } from "@/widgets/ChangeWithArrow";
import { spotStats, useTokenOverview } from "./spot";

const HOURS_PER_YEAR = 24 * 365;
/** fixed-width slot for short live stats ("$1.23B", "3h 12m") so neighbours don't shift */
const SHORT_STAT = "inline-block min-w-[7ch] tabular-nums";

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

/** Market-header widget stats: 24h change, high/low, volume, OI, then funding + next payment (perps), FDV/liquidity/age (spot) or "Ends in" (predictions). */
export function MarketStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  const price = (value?: number) => (value === undefined ? "—" : formatTickerPrice(market, value));
  return (
    <div className="flex items-center gap-6 whitespace-nowrap *:h-10 *:justify-center *:border-l *:border-line *:pl-6">
      <Stat label="Change 24h">
        <ChangeWithArrow value={ticker.change24h} className="min-w-[9ch] justify-start" />
      </Stat>
      <Stat label="24H High / Low">
        <span className="inline-block min-w-[19ch] tabular-nums">
          {price(ticker.high24h)} / {price(ticker.low24h)}
        </span>
      </Stat>
      <Stat label="Volume 24h">
        <span className={SHORT_STAT}>{ticker.volume24h === undefined ? "—" : formatCompactUsd(ticker.volume24h)}</span>
      </Stat>
      {ticker.openInterestUsd !== undefined && (
        <Stat label="Open interest">
          <span className={SHORT_STAT}>{formatCompactUsd(ticker.openInterestUsd)}</span>
        </Stat>
      )}
      {market.kind === "prediction" ? (
        <EndsIn market={market} />
      ) : isVenueSpot(market) ? null : market.kind === "spot" ? (
        <SpotStats mint={market.symbol} />
      ) : (
        <>
          <Stat label="Est. Funding APR (L/S)">
            <span className="inline-block min-w-[17ch] tabular-nums">
              {formatApr(ticker.fundingLong)} / {formatApr(ticker.fundingShort)}
            </span>
          </Stat>
          <Stat label="Next funding payment">
            <Countdown until={(now) => ticker.nextFundingAt ?? nextHourAt(now)} />
          </Stat>
        </>
      )}
    </div>
  );
}

function formatApr(hourly = 0) {
  return formatPct(hourly * HOURS_PER_YEAR);
}

/** Fallback when the venue doesn't report it: funding pays at the top of each hour. */
function nextHourAt(now: number) {
  const next = new Date(now);
  next.setMinutes(60, 0, 0);
  return next.getTime();
}

function SpotStats({ mint }: { mint: string }) {
  const overview = useTokenOverview(mint);
  return spotStats(overview).map((s) => (
    <Stat key={s.label} label={s.label}>
      <span className={SHORT_STAT}>{s.value}</span>
    </Stat>
  ));
}

function EndsIn({ market }: { market: Market }) {
  const endsAt = useMarket((s) => s.events.find((e) => e.id === market.eventId)?.endsAt);
  if (endsAt === undefined) return null;
  return (
    <Stat label="Ends in">
      <Countdown until={() => endsAt} />
    </Stat>
  );
}

/** The only per-second re-render in the stats, so it stays a leaf. */
function Countdown({ until }: { until: (now: number) => number }) {
  const now = useNow();
  return <span className={SHORT_STAT}>{formatCountdown(until(now), now)}</span>;
}

function Stat({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex shrink-0 flex-col gap-1">
      <span className="text-[12px] text-muted-foreground">{label}</span>
      <span className="text-[15px] font-medium">{children}</span>
    </div>
  );
}
