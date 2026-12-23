import { CoinGeckoLogo } from "@/components/CoinGecko";
import { useState } from "react";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { source } from "@/data/source";
import { formatTimeAgo } from "@/lib/format";
import { openExternal } from "@/lib/persist";
import { useNow } from "@/lib/useNow";
import { usePoll } from "@/lib/usePoll";
import type { MarketRef, NewsItem } from "@/model";
import { WidgetEmpty, WidgetLoading } from "@/board/WidgetStates";
import { useBoards } from "@/store/boards";
import { findMarket, useMarket } from "@/store/market";
import type { WidgetModule } from "@/widgets/types";
import { mergeNews } from "./merge";

const CG_POLL_MS = 300_000;

type Filter = "coin" | "all";
export type NewsConfig = { market: MarketRef; filter: Filter };

function View({ id, config, market }: { id: string; config: NewsConfig; market: MarketRef }) {
  const rss = useMarket((s) => s.news);
  // CoinGecko errors (off, budget) just leave the RSS feed.
  const cg = usePoll(() => source.cgNews(), CG_POLL_MS, []).data;
  const news = cg ? mergeNews(rss, cg) : rss;
  const booting = useMarket((s) => Object.values(s.feeds).every((f) => f.status === "loading"));
  const now = useNow();
  const [seenAt, setSeenAt] = useState(Date.now);

  const coin = findMarket(market)?.kind === "perp" ? market.symbol : undefined;
  const filter: Filter = coin ? config.filter : "all";
  const setFilter = (f: Filter) => useBoards.getState().updateWidget(id, { config: { ...config, filter: f } });
  const items = filter === "coin" && coin ? news.filter((n) => n.coins.includes(coin)) : news;
  const markSeen = () => setSeenAt(Date.now());

  if (booting) return <WidgetLoading />;

  return (
    <div className="flex h-full flex-col">
      {coin && (
        <div className="shrink-0 px-3 pt-2">
          <ToggleGroup
            type="single"
            size="sm"
            variant="outline"
            value={filter}
            onValueChange={(v) => v && setFilter(v as Filter)}
            aria-label="News filter"
          >
            <ToggleGroupItem value="coin">{coin}</ToggleGroupItem>
            <ToggleGroupItem value="all">All</ToggleGroupItem>
          </ToggleGroup>
        </div>
      )}
      {items.length === 0 ? (
        <WidgetEmpty
          message={filter === "coin" ? `No news for ${coin} yet.` : "No news yet."}
          action={filter === "coin" ? { label: "Show all", onClick: () => setFilter("all") } : undefined}
        />
      ) : (
        <ul onMouseEnter={markSeen} className="min-h-0 flex-1 overflow-y-auto py-1">
          {items.map((item) => (
            <NewsRow key={item.id} item={item} unread={item.publishedAt > seenAt} now={now} onOpen={markSeen} />
          ))}
        </ul>
      )}
    </div>
  );
}

function NewsRow({ item, unread, now, onOpen }: { item: NewsItem; unread: boolean; now: number; onOpen: () => void }) {
  const open = () => {
    onOpen();
    void openExternal(item.url);
  };
  return (
    <li>
      <button type="button" onClick={open} className="flex w-full gap-2.5 px-3 py-2 text-left hover:bg-panel-2">
        <span
          title={item.source}
          aria-hidden
          className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-panel-2 text-[11px] font-semibold"
        >
          {item.source === "CoinGecko" ? <CoinGeckoLogo size={14} /> : item.source[0]}
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="line-clamp-2 text-[12px] leading-snug">{item.title}</span>
          <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <span>{item.source}</span>
            <span className="tabular-nums">{formatTimeAgo(item.publishedAt, now)}</span>
            {item.coins.map((c) => (
              <span key={c} className="rounded-sm bg-panel-2 px-1 text-foreground">
                {c}
              </span>
            ))}
          </span>
        </span>
        {unread && (
          <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-up">
            <span className="sr-only">Unread</span>
          </span>
        )}
      </button>
    </li>
  );
}

function Settings({ config, onChange }: { config: NewsConfig; onChange: (c: NewsConfig) => void }) {
  return (
    <div className="flex items-center justify-between text-[12px]">
      <span className="text-muted-foreground">Show</span>
      <ToggleGroup
        type="single"
        size="sm"
        variant="outline"
        value={config.filter}
        onValueChange={(v) => v && onChange({ ...config, filter: v as Filter })}
      >
        <ToggleGroupItem value="coin">Linked coin</ToggleGroupItem>
        <ToggleGroupItem value="all">All</ToggleGroupItem>
      </ToggleGroup>
    </div>
  );
}

const news: WidgetModule<NewsConfig> = {
  type: "news",
  title: "News feed",
  defaultConfig: { market: { symbol: "SOL", venue: "phoenix" }, filter: "coin" },
  defaultSize: { w: 4, h: 10 },
  minSize: { w: 3, h: 6 },
  Settings,
  View,
  group: "Market data",
  usesMarket: true,
  dataBy: "coingecko",
};

export default news;
