import type { WidgetType } from "@/store/boards";
import type { AnyWidgetModule, WidgetGroup } from "@/widgets/types";
import marketHeader from "@/widgets/market-header";
import chart from "@/widgets/chart";
import orderbook from "@/widgets/orderbook";
import watchlist from "@/widgets/watchlist";
import positions from "@/widgets/positions";
import balances from "@/widgets/balances";
import orderTicket from "@/widgets/order-ticket";
import news from "@/widgets/news";
import eventCard from "@/widgets/event-card";
import openOrders from "@/widgets/open-orders";
import eventExplorer from "@/widgets/event-explorer";
import calendar from "@/widgets/calendar";
import funding from "@/widgets/funding";
import oi from "@/widgets/oi";
import screener from "@/widgets/screener";
import fills from "@/widgets/fills";
import trades from "@/widgets/trades";
import liquidations from "@/widgets/liquidations";

/** type → module. Built in v1. */
export const REGISTRY: Partial<Record<WidgetType, AnyWidgetModule>> = Object.fromEntries(
  [marketHeader, chart, orderbook, watchlist, positions, balances, orderTicket, news, eventCard, openOrders, eventExplorer, calendar, funding, oi, screener, fills, trades, liquidations].map((m) => [m.type, m]),
);

/** All 18 agreed types (vault Widgets.md); unbuilt ones show "Coming soon" in the palette. */
export const CATALOG: { type: WidgetType; title: string; group: WidgetGroup; blurb: string }[] = [
  { type: "chart", title: "Chart", group: "Market data", blurb: "Candles, volume, indicators" },
  { type: "orderbook", title: "Orderbook", group: "Market data", blurb: "Per venue or merged ladder" },
  { type: "trades", title: "Trades tape", group: "Market data", blurb: "Recent fills" },
  { type: "market-header", title: "Market header", group: "Market data", blurb: "Price, 24h change, funding" },
  { type: "funding", title: "Funding compare", group: "Market data", blurb: "Funding APR across venues" },
  { type: "oi", title: "OI / Long-short", group: "Market data", blurb: "Open interest and skew" },
  { type: "liquidations", title: "Liquidations feed", group: "Market data", blurb: "Live liquidations" },
  { type: "watchlist", title: "Watchlist", group: "Market data", blurb: "Click a row to drive a link group" },
  { type: "screener", title: "Screener", group: "Market data", blurb: "All markets, sort and filter" },
  { type: "event-card", title: "Event card", group: "Prediction", blurb: "Outcomes, odds, quick buy" },
  { type: "event-explorer", title: "Event explorer", group: "Prediction", blurb: "Search prediction events" },
  { type: "balances", title: "Balances", group: "Account", blurb: "Per venue and unified total" },
  { type: "positions", title: "Positions", group: "Account", blurb: "All venues, one table" },
  { type: "open-orders", title: "Open orders", group: "Account", blurb: "Cancel resting orders" },
  { type: "fills", title: "Fills / PnL", group: "Account", blurb: "History and realized PnL" },
  { type: "order-ticket", title: "Order ticket", group: "Trading", blurb: "Long, short, Yes, No" },
  { type: "news", title: "News feed", group: "News", blurb: "Filtered by linked coin" },
  { type: "calendar", title: "Calendar", group: "News", blurb: "Unlocks, macro, resolutions" },
];
