import type { ReactNode } from "react";
import { CoinIcon, VenueLogo } from "@/components/market";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { formatCompactUsd, formatCountdown, formatPct } from "@/lib/format";
import { useNow } from "@/lib/useNow";
import type { Market, MarketRef, Ticker } from "@/model";
import { FeedGate, WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { useBoards } from "@/store/boards";
import { findMarket, useMarket } from "@/store/market";
import { ChangeWithArrow } from "@/widgets/ChangeWithArrow";
import { formatTickerPrice, LastPrice } from "@/widgets/market-header/MarketStats";
import type { WidgetModule } from "@/widgets/types";
import { fundingApr, nextFundingAt } from "./fields";
import { MoveHex } from "./MoveHex";
import { VolSurface } from "./VolSurface";

type Config = { market?: MarketRef; view?: "stats" | "volatility" };

const MISSING = "—";

function View({ id, config, market: ref }: { id: string; config: Config; market: MarketRef }) {
  const market = findMarket(ref);
  if (!market) return <WidgetEmpty message="Market not found." />;
  const view = config.view ?? "stats";
  return (
    <div className="flex h-full flex-col">
      <ToggleGroup
        type="single"
        size="sm"
        variant="outline"
        value={view}
        onValueChange={(v) => v && useBoards.getState().updateWidget(id, { config: { ...config, view: v as Config["view"] } })}
        aria-label="View"
        className="shrink-0 px-3 pt-2"
      >
        <ToggleGroupItem value="stats">Stats</ToggleGroupItem>
        <ToggleGroupItem value="volatility">Volatility</ToggleGroupItem>
      </ToggleGroup>
      <div className="min-h-0 flex-1">
        {view === "volatility" ? (
          <VolSurface coin={market.symbol} />
        ) : (
          <FeedGate venues={[market.venue]}>
            <Card market={market} />
          </FeedGate>
        )}
      </div>
    </div>
  );
}

function Card({ market }: { market: Market }) {
  useSubs([tickerSub(market)]);
  const ticker = useMarket((s) => s.tickers[market.id]);
  if (!ticker) return <WidgetLoading rows={6} />;

  const price = (value?: number) => (value === undefined ? MISSING : formatTickerPrice(market, value));
  const usd = (value?: number) => (value === undefined ? MISSING : formatCompactUsd(value));
  const apr = (hourly?: number) => {
    const value = fundingApr(hourly);
    return value === undefined ? MISSING : formatPct(value);
  };

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-3 text-[12px]">
      <div className="flex items-center gap-2">
        <CoinIcon symbol={market.symbol} size={20} />
        <span className="font-medium">{market.symbol}</span>
        <VenueLogo venue={market.venue} size={12} />
      </div>
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <LastPrice market={market} ticker={ticker} className="text-[24px] leading-none font-semibold" />
        <ChangeWithArrow value={ticker.change24h} />
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5">
        <Stat label="Mark">{price(ticker.mark)}</Stat>
        <Stat label="Index">{price(ticker.indexPrice)}</Stat>
        <Stat label="Open interest">{usd(ticker.openInterestUsd)}</Stat>
        <Stat label="Volume 24h">{usd(ticker.volume24h)}</Stat>
        <Stat label="Funding APR (L/S)">
          {apr(ticker.fundingLong)} / {apr(ticker.fundingShort)}
        </Stat>
        <Stat label="Next funding">
          <FundingCountdown ticker={ticker} />
        </Stat>
      </dl>
      <MoveHex market={market} />
    </div>
  );
}

function Stat({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="text-right tabular-nums">{children}</dd>
    </>
  );
}

/** The only per-second re-render, so it stays a leaf. */
function FundingCountdown({ ticker }: { ticker: Ticker }) {
  const now = useNow();
  return <>{formatCountdown(nextFundingAt(ticker, now), now)}</>;
}

function Settings(_: { config: Config; onChange: (c: Config) => void }) {
  return <p className="text-[12px] text-muted-foreground">Follows the selected market. Volatility: BTC and ETH options, from Deribit.</p>;
}

const market: WidgetModule<Config> = {
  type: "market",
  title: "Market",
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" } },
  defaultSize: { w: 4, h: 13 },
  minSize: { w: 2, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  supports: (m) => (m.kind === "perp" ? true : "Perps only"),
};

export default market;
