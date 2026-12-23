import { iconOf, isToken, isVenueSpot } from "@/lib/venueSpot";
import { TokenIcon } from "@/components/TokenIcon";
import { IconChevronDown } from "@tabler/icons-react";
import { CoinIcon, FlashNumber, VenueLogo } from "@/components/market";
import { formatCents, formatCompactUsd, formatPct, formatSignedUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import { cn } from "@/lib/utils";
import type { Market, MarketRef, Ticker } from "@/model";
import { WidgetHeader, WidgetMarketPicker } from "@/board/WidgetFrame";
import { tickerSub, useSubs } from "@/data/connect";
import { FOCUS_RING } from "@/shell/navClasses";
import { marketLabel, useMarket } from "@/store/market";
import { formatTickerPrice } from "@/widgets/market-header/MarketStats";
import { spotStats, useTokenOverview } from "@/widgets/market-header/spot";
import { SafetyBadge } from "@/widgets/token-safety/SafetyBadge";
import { StatColumn } from "./StatColumn";
import { changeAbs, formatHms, headerTitle } from "./stats";

const DASH = "–";
const FUNDING_DECIMALS = 4;

/** The chart widget's title bar: frame controls around market identity (picker trigger) + label-over-value stats. */
export function MarketHeaderRow({ market, marketRef }: { market?: Market; marketRef: MarketRef }) {
  return (
    <WidgetHeader className="h-11 gap-3">
      <MarketIdentity market={market} marketRef={marketRef} />
      {market && <MarketStats market={market} />}
    </WidgetHeader>
  );
}

function MarketIdentity({ market, marketRef }: { market?: Market; marketRef: MarketRef }) {
  return (
    <div className="flex min-w-0 shrink-0 items-center gap-2">
      <WidgetMarketPicker>
        <button type="button" className={cn("flex min-w-0 items-center gap-2 rounded-md px-1 py-0.5 hover:bg-panel-2", FOCUS_RING)}>
          {market && <MarketLogo market={market} />}
          <span className="max-w-64 truncate text-[15px] font-semibold">{market ? headerTitle(market) : marketLabel(marketRef)}</span>
          {market?.kind === "perp" && <VenueLogo venue={market.venue} size={13} />}
          <IconChevronDown className="h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden />
        </button>
      </WidgetMarketPicker>
      {market && isToken(market) && <SafetyBadge mint={market.symbol} />}
      {market?.maxLeverage !== undefined && (
        <span className="rounded-chip bg-up/15 px-1.5 py-0.5 tabular-nums text-[11px] font-medium text-up">{market.maxLeverage}x</span>
      )}
    </div>
  );
}

function MarketLogo({ market }: { market: Market }) {
  if (market.kind === "prediction") return <VenueLogo venue={market.venue} size={20} />;
  if (isToken(market)) return <TokenIcon mint={market.symbol} symbol={market.name} size={20} className="" />;
  return <CoinIcon {...iconOf(market)} size={20} />;
}

function MarketStats({ market }: { market: Market }) {
  useSubs([tickerSub(market)]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  return (
    <div className="flex min-w-0 flex-1 items-center gap-5 overflow-x-auto px-2 whitespace-nowrap [scrollbar-width:none]">
      {ticker && market.kind === "perp" && <PerpStats market={market} ticker={ticker} />}
      {ticker && isToken(market) && <SpotStats market={market} ticker={ticker} />}
      {ticker && isVenueSpot(market) && <VenueSpotStats market={market} ticker={ticker} />}
      {ticker && market.kind === "prediction" && <PredictionStats market={market} ticker={ticker} />}
    </div>
  );
}

function PerpStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  const price = (v?: number) => (v === undefined ? DASH : formatTickerPrice(market, v));
  return (
    <>
      <StatColumn label="Mark" hint="Price used for margin, unrealized PnL and liquidations.">
        <FlashNumber value={ticker.mark ?? ticker.last}>{price(ticker.mark)}</FlashNumber>
      </StatColumn>
      <StatColumn label="Oracle" hint="Index price from external spot markets. Funding tracks mark against it.">
        {price(ticker.indexPrice)}
      </StatColumn>
      <ChangeStat market={market} ticker={ticker} />
      <VolumeStat ticker={ticker} />
      <StatColumn label="Open Interest" hint="Total value of open positions on this market.">
        {ticker.openInterestUsd === undefined ? DASH : formatCompactUsd(ticker.openInterestUsd)}
      </StatColumn>
      <StatColumn label="Funding / Countdown" hint="Hourly funding rate paid by longs to shorts (negative: shorts pay), and time to the next payment.">
        <span className={cn(ticker.fundingLong !== undefined && (ticker.fundingLong < 0 ? "text-neg" : "text-pos"))}>
          {ticker.fundingLong === undefined ? DASH : formatPct(ticker.fundingLong, FUNDING_DECIMALS)}
        </span>
        {" / "}
        <FundingCountdown at={ticker.nextFundingAt} />
      </StatColumn>
    </>
  );
}

function PredictionStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  return (
    <>
      <StatColumn label="Price" hint="Last Yes price.">
        <FlashNumber value={ticker.last}>{formatTickerPrice(market, ticker.last)}</FlashNumber>
      </StatColumn>
      <ChangeStat market={market} ticker={ticker} />
      <VolumeStat ticker={ticker} />
    </>
  );
}

function VenueSpotStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  return (
    <>
      <StatColumn label="Price" hint="Last trade on the venue's own book.">
        <FlashNumber value={ticker.last}>{formatTickerPrice(market, ticker.last)}</FlashNumber>
      </StatColumn>
      <ChangeStat market={market} ticker={ticker} />
      <VolumeStat ticker={ticker} />
    </>
  );
}

function SpotStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  const overview = useTokenOverview(market.symbol);
  return (
    <>
      <StatColumn label="Price" hint="USD price in the token's main pool.">
        <FlashNumber value={ticker.last}>{formatTickerPrice(market, ticker.last)}</FlashNumber>
      </StatColumn>
      <ChangeStat market={market} ticker={ticker} />
      <VolumeStat ticker={ticker} />
      {spotStats(overview).map((s) => (
        <StatColumn key={s.label} label={s.label} hint={s.hint}>
          {s.value}
        </StatColumn>
      ))}
    </>
  );
}

function ChangeStat({ market, ticker }: { market: Market; ticker: Ticker }) {
  const abs = changeAbs(ticker.last, ticker.change24h);
  const absText = market.kind === "prediction" ? `${abs < 0 ? "−" : "+"}${formatCents(Math.abs(abs))}` : formatSignedUsd(abs, market.decimals);
  return (
    <StatColumn label="24h Change" hint="Price change over the last 24 hours, absolute and percent.">
      <span className={ticker.change24h < 0 ? "text-neg" : "text-pos"}>
        {absText} / {formatPct(ticker.change24h)}
      </span>
    </StatColumn>
  );
}

function VolumeStat({ ticker }: { ticker: Ticker }) {
  return (
    <StatColumn label="24h Volume" hint="Notional traded over the last 24 hours.">
      {ticker.volume24h === undefined ? DASH : formatCompactUsd(ticker.volume24h)}
    </StatColumn>
  );
}

/** The only per-second re-render in the row, so it stays a leaf. */
function FundingCountdown({ at }: { at?: number }) {
  const now = useNow();
  return <span className="text-muted-foreground">{at === undefined ? DASH : formatHms(at - now)}</span>;
}
