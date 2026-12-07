import type { ReactNode } from "react";
import { ChangeText, CoinIcon, FlashNumber, VenueLogo } from "@/components/market";
import { formatCents, formatCompactUsd, formatCountdown, formatNumber, formatPct, formatUsd } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import type { Market, MarketRef, Ticker } from "@/model";
import { FeedGate, WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";

type Config = { market?: MarketRef };

const HOURS_PER_YEAR = 24 * 365;

function View({ market: ref }: { config: Config; market: MarketRef }) {
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  return (
    <FeedGate venues={[market.venue]}>
      <Header market={market} />
    </FeedGate>
  );
}

function Header({ market }: { market: Market }) {
  useSubs([tickerSub(market)]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  if (!ticker) return <WidgetLoading rows={2} />;
  const isPrediction = market.kind === "prediction";
  const price = (v: number) => (isPrediction ? formatCents(v) : formatUsd(v, market.decimals));

  return (
    <div className="flex h-full items-center gap-6 overflow-x-auto px-4 whitespace-nowrap">
      {isPrediction ? (
        <VenueLogo venue={market.venue} size={56} className="rounded-[16px]" />
      ) : (
        <CoinIcon symbol={market.symbol} size={56} />
      )}

      <div className="flex items-baseline gap-2">
        <FlashNumber value={ticker.last} className="text-[40px] leading-none font-semibold">
          {price(ticker.last)}
        </FlashNumber>
        {isPrediction && (
          <span className="text-[15px] font-medium text-muted-foreground">{formatNumber(ticker.last * 100, 0)}% Yes</span>
        )}
      </div>

      <Divider />
      <Stat label="Change 24h">
        <ChangeText value={ticker.change24h} /> <span className="text-muted-foreground">(1d)</span>
      </Stat>
      <Divider />
      <Stat label="24H High / Low">
        <span className="font-mono">
          {ticker.high24h === undefined ? "—" : price(ticker.high24h)} / {ticker.low24h === undefined ? "—" : price(ticker.low24h)}
        </span>
      </Stat>
      <Divider />
      {ticker.openInterestUsd !== undefined && (
        <>
          <Stat label="Open interest">
            <span className="font-mono">{formatCompactUsd(ticker.openInterestUsd)}</span>
          </Stat>
          <Divider />
        </>
      )}
      {isPrediction ? <PredictionStats market={market} ticker={ticker} /> : <FundingStat ticker={ticker} />}
    </div>
  );
}

function FundingStat({ ticker }: { ticker: Ticker }) {
  const apr = (hourly = 0) => formatPct(hourly * HOURS_PER_YEAR);
  return (
    <Stat label="Est. Funding APR (L/S)">
      <span className="font-mono">
        {apr(ticker.fundingLong)} / {apr(ticker.fundingShort)}
      </span>
    </Stat>
  );
}

function PredictionStats({ market, ticker }: { market: Market; ticker: Ticker }) {
  const now = useNow();
  const event = useMarket((s) => s.events.find((e) => e.id === market.eventId));
  return (
    <>
      <Stat label="Volume">
        <span className="font-mono">{ticker.volume24h === undefined ? "—" : formatCompactUsd(ticker.volume24h)}</span>
      </Stat>
      {event && (
        <>
          <Divider />
          <Stat label="Ends in">
            <span className="font-mono">{formatCountdown(event.endsAt, now)}</span>
          </Stat>
        </>
      )}
    </>
  );
}

function Stat({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex shrink-0 flex-col gap-1">
      <span className="text-[12px] text-muted-foreground">{label}</span>
      <span className="text-[15px] font-medium">{children}</span>
    </div>
  );
}

function Divider() {
  return <span aria-hidden className="h-10 w-px shrink-0 bg-line" />;
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Follows the selected market. No options.</p>;
}

const marketHeader: WidgetModule<Config> = {
  type: "market-header",
  title: "Market header",
  defaultConfig: {},
  defaultSize: { w: 12, h: 3 },
  minSize: { w: 6, h: 3 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
};

export default marketHeader;
