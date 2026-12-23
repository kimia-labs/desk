import { iconOf, isToken } from "@/lib/venueSpot";
import { useState } from "react";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { formatNumber } from "@/lib/format";
import type { Market, MarketRef } from "@/model";
import { WidgetEmpty } from "@/board/WidgetStates";
import { useWidgetLink } from "@/store/boards";
import { useUi } from "@/store/ui";
import { SPOT_HAS_NO_BOOK, groupLevels, inQuote, withTotals, type BookLevel, type Row } from "@/widgets/orderbook/book";
import { Ladder, bookPriceFormatter, sizeDecimals } from "@/widgets/orderbook/Ladder";
import { useBookLevels } from "@/widgets/orderbook/useBookLevels";
import { Tape } from "@/widgets/trades";
import type { BookPrefs, SizeUnit } from "../chartConfig";

type PanelTab = "book" | "trades";
type Props = { id: string; market: Market; marketRef: MarketRef; prefs: BookPrefs; onPrefs: (prefs: BookPrefs) => void };

const DEPTH = 20;
const GROUPINGS = [1, 2, 5, 10, 100];
const TRIGGER = "h-6 gap-1 px-2 text-[11px]";

export function BookPanel({ id, market, marketRef, prefs, onPrefs }: Props) {
  const [tab, setTab] = useState<PanelTab>("book");
  return (
    <aside aria-label="Order book" className="flex w-60 shrink-0 flex-col border-l border-line">
      <Tabs value={tab} onValueChange={(v) => setTab(v as PanelTab)} className="shrink-0 px-2 pt-1.5">
        <TabsList className="h-7">
          <TabsTrigger value="book" className="text-[12px]">
            Order Book
          </TabsTrigger>
          <TabsTrigger value="trades" className="text-[12px]">
            Trades
          </TabsTrigger>
        </TabsList>
      </Tabs>
      {tab === "book" ? (
        isToken(market) ? (
          <WidgetEmpty message={SPOT_HAS_NO_BOOK} />
        ) : (
          <BookTab id={id} market={market} prefs={prefs} onPrefs={onPrefs} />
        )
      ) : (
        <div className="min-h-0 flex-1">
          <Tape market={marketRef} pick="trades" empty="Waiting for trades." />
        </div>
      )}
    </aside>
  );
}

function BookTab({ id, market, prefs, onPrefs }: Omit<Props, "marketRef">) {
  const link = useWidgetLink(id);
  const raw = useBookLevels([market], false, DEPTH);
  const step = market.tick * prefs.grouping;
  const toRows = (levels: BookLevel[]) => withTotals(prefs.unit === "usd" ? inQuote(levels) : levels);
  const bids = toRows(groupLevels(raw.bids, step, false).slice(0, DEPTH));
  const asks = toRows(groupLevels(raw.asks, step, true).slice(0, DEPTH));
  const decimals = prefs.unit === "usd" ? 0 : sizeDecimals(market);
  const pick = (row: Row) => useUi.getState().sendTicketIntent({ link, market: { symbol: market.symbol, venue: row.venue }, price: row.price });

  return (
    <>
      <BookControls market={market} prefs={prefs} onPrefs={onPrefs} />
      {bids.length || asks.length ? (
        <Ladder key={`${market.id}:${step}:${prefs.unit}`} bids={bids} asks={asks} merged={false} fmt={bookPriceFormatter(market)} fmtSize={(n) => formatNumber(n, decimals)} onPick={pick} />
      ) : (
        <WidgetEmpty message="No orders on the book." />
      )}
    </>
  );
}

function BookControls({ market, prefs, onPrefs }: { market: Market; prefs: BookPrefs; onPrefs: (prefs: BookPrefs) => void }) {
  const tickLabel = (g: number) => formatNumber(market.tick * g, Math.max(0, -Math.floor(Math.log10(market.tick * g))));
  return (
    <div className="flex shrink-0 items-center justify-between gap-2 px-2 pt-1.5">
      <Select value={String(prefs.grouping)} onValueChange={(v) => onPrefs({ ...prefs, grouping: Number(v) })}>
        <SelectTrigger size="sm" aria-label="Tick size" className={TRIGGER}>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {GROUPINGS.map((g) => (
            <SelectItem key={g} value={String(g)}>
              {tickLabel(g)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Select value={prefs.unit} onValueChange={(v) => onPrefs({ ...prefs, unit: v as SizeUnit })}>
        <SelectTrigger size="sm" aria-label="Size unit" className={TRIGGER}>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="coin">{iconOf(market).symbol}</SelectItem>
          <SelectItem value="usd">USDC</SelectItem>
        </SelectContent>
      </Select>
    </div>
  );
}
