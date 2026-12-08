import type { CSSProperties } from "react";
import { IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { ChangeText, CoinIcon } from "@/components/market";
import { formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Market, MarketRef, Ticker } from "@/model";
import { MarketPicker } from "@/board/marketPicker/MarketPicker";
import { FeedGate, WidgetEmpty } from "@/board/WidgetStates";
import { tickerSub, useSubs } from "@/data/connect";
import { useBoards, useWidgetLink } from "@/store/boards";
import { useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import type { WidgetModule } from "@/widgets/types";
import { tickerMarkets, TOP_COUNT } from "./pick";

/** empty = top perps by 24h volume */
type Config = { markets: MarketRef[] };

const SECONDS_PER_ITEM = 4;
const MARQUEE_KEYFRAMES = "@keyframes tickers-marquee { from { transform: translateX(0) } to { transform: translateX(-50%) } }";
const same = (a: MarketRef, b: MarketRef) => a.symbol === b.symbol && a.venue === b.venue;

function View({ id, config }: { id: string; config: Config }) {
  const link = useWidgetLink(id);
  const all = useMarket((s) => s.markets);
  const tickers = useSampledTickers();
  const candidates = config.markets.length ? tickerMarkets(all, tickers, config.markets) : all.filter((m) => m.kind === "perp");
  useSubs(candidates.map(tickerSub));
  const shown = tickerMarkets(all, tickers, config.markets);

  if (!shown.length) return <WidgetEmpty message="No markets to show." />;
  const select = link === "none" ? undefined : (ref: MarketRef) => useBoards.getState().setLinkMarket(link, ref);

  return (
    <FeedGate venues={[...new Set(shown.map((m) => m.venue))]} partial>
      <Marquee markets={shown} tickers={tickers} onSelect={select} />
    </FeedGate>
  );
}

type MarqueeProps = { markets: Market[]; tickers: Record<string, Ticker>; onSelect?: (ref: MarketRef) => void };

/** Two copies slide left by half their width, so the loop is seamless. Reduced motion: one static, scrollable copy. */
function Marquee({ markets, tickers, onSelect }: MarqueeProps) {
  const items = (copy: number) =>
    markets.map((m) => <Item key={`${copy}:${m.id}`} market={m} ticker={tickers[m.id]} onSelect={onSelect} hidden={copy > 0} />);
  const duration = { "--marquee-duration": `${markets.length * SECONDS_PER_ITEM}s` } as CSSProperties;

  return (
    <div className="group flex h-full items-center overflow-hidden motion-reduce:overflow-x-auto">
      <style>{MARQUEE_KEYFRAMES}</style>
      <div
        style={duration}
        className="flex w-max animate-[tickers-marquee_var(--marquee-duration)_linear_infinite] group-focus-within:[animation-play-state:paused] group-hover:[animation-play-state:paused] motion-reduce:animate-none"
      >
        {items(0)}
        {items(1)}
      </div>
    </div>
  );
}

type ItemProps = { market: Market; ticker?: Ticker; onSelect?: (ref: MarketRef) => void; hidden: boolean };

/** The second marquee copy is decorative: hidden from assistive tech and focus, gone under reduced motion. */
function Item({ market, ticker, onSelect, hidden }: ItemProps) {
  return (
    <button
      type="button"
      disabled={!onSelect}
      onClick={() => onSelect?.({ symbol: market.symbol, venue: market.venue })}
      aria-hidden={hidden || undefined}
      tabIndex={hidden ? -1 : undefined}
      aria-label={onSelect ? `Show ${market.symbol} in link group` : undefined}
      className={cn(
        "flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1 text-[12px] whitespace-nowrap enabled:hover:bg-panel-2",
        hidden && "motion-reduce:hidden",
      )}
    >
      <CoinIcon symbol={market.symbol} size={14} />
      <span className="font-medium">{market.symbol}</span>
      <span className="font-mono tabular-nums">{ticker ? formatNumber(ticker.last, market.decimals) : "—"}</span>
      {ticker && <ChangeText value={ticker.change24h} className="tabular-nums" />}
    </button>
  );
}

function Settings({ config, onChange }: { config: Config; onChange: (c: Config) => void }) {
  const add = (ref: MarketRef) => !config.markets.some((r) => same(r, ref)) && onChange({ markets: [...config.markets, ref] });
  const remove = (ref: MarketRef) => onChange({ markets: config.markets.filter((r) => !same(r, ref)) });

  return (
    <div className="flex flex-col gap-2 text-[12px]">
      <div className="flex items-center justify-between">
        <span className="text-muted-foreground">
          {config.markets.length ? "Markets" : `Showing top ${TOP_COUNT} by 24h volume`}
        </span>
        <MarketPicker onSelect={add} supports={(m) => (m.kind === "perp" ? true : "Perps only")}>
          <Button variant="ghost" size="icon-xs" aria-label="Add market to tickers">
            <IconPlus aria-hidden />
          </Button>
        </MarketPicker>
      </div>
      {config.markets.map((ref) => (
        <div key={`${ref.venue}:${ref.symbol}`} className="flex items-center justify-between">
          <span className="flex items-center gap-1.5">
            <CoinIcon symbol={ref.symbol} size={14} /> {ref.symbol}
          </span>
          <Button variant="ghost" size="icon-xs" aria-label={`Remove ${ref.symbol}`} onClick={() => remove(ref)}>
            <IconX aria-hidden />
          </Button>
        </div>
      ))}
      {config.markets.length > 0 && (
        <Button variant="secondary" size="sm" onClick={() => onChange({ markets: [] })}>
          Reset to top by volume
        </Button>
      )}
    </div>
  );
}

const tickers: WidgetModule<Config> = {
  type: "tickers",
  title: "Tickers",
  defaultConfig: { markets: [] },
  defaultSize: { w: 12, h: 2 },
  minSize: { w: 3, h: 2 },
  Settings,
  View,
  group: "Market data",
  usesMarket: false,
};

export default tickers;
