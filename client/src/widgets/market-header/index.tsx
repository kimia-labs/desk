import { iconOf, isToken } from "@/lib/venueSpot";
import { TokenIcon } from "@/components/TokenIcon";
import { CoinIcon, VenueLogo } from "@/components/market";
import type { Market, MarketRef } from "@/model";
import { FeedGate, WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { useResolvedMarket } from "@/board/marketPicker/useResolvedMarket";
import { useMarket } from "@/store/market";
import { SafetyBadge } from "@/widgets/token-safety/SafetyBadge";
import type { WidgetModule } from "@/widgets/types";
import { LastPrice, MarketStats } from "./MarketStats";

type Config = { market?: MarketRef };

function View({ market: ref }: { config: Config; market: MarketRef }) {
  const market = useResolvedMarket(ref);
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

  return (
    <div className="flex h-full items-center gap-6 overflow-x-auto px-4 whitespace-nowrap">
      {market.kind === "prediction" ? (
        <VenueLogo venue={market.venue} size={56} className="rounded-[16px]" />
      ) : (
        isToken(market) ? <TokenIcon mint={market.symbol} symbol={market.name} size={56} className="" /> : <CoinIcon {...iconOf(market)} size={56} />
      )}
      <span className="text-[15px]">
        <LastPrice market={market} ticker={ticker} className="inline-block min-w-[10ch] text-[40px] leading-none font-semibold" />
      </span>
      {isToken(market) && <SafetyBadge mint={market.symbol} />}
      <MarketStats market={market} ticker={ticker} />
    </div>
  );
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
