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
import fundingArb from "@/widgets/funding-arb";
import oi from "@/widgets/oi";
import screener from "@/widgets/screener";
import fills from "@/widgets/fills";
import trades from "@/widgets/trades";
import liquidations from "@/widgets/liquidations";
import algos from "@/widgets/algos";
import dom from "@/widgets/dom";
import market from "@/widgets/market";
import aggr from "@/widgets/aggr";
import tickers from "@/widgets/tickers";
import margin from "@/widgets/margin";
import activity from "@/widgets/activity";
import complexOrders from "@/widgets/complex-orders";
import cli from "@/widgets/cli";

const MODULES: AnyWidgetModule[] = [
  ...[marketHeader, chart, orderbook, watchlist, positions, balances, orderTicket, algos, news, eventCard, openOrders, eventExplorer, calendar],
  ...[funding, fundingArb, oi, screener, fills, trades, liquidations, dom, market, aggr, tickers, margin, activity, complexOrders, cli],
];

/** type → module. Types without one show "Coming soon" in the palette. */
export const REGISTRY: Partial<Record<WidgetType, AnyWidgetModule>> = Object.fromEntries(MODULES.map((m) => [m.type, m]));

/** All agreed types (vault Widgets.md); unbuilt ones show "Coming soon" in the palette. */
export const CATALOG: { type: WidgetType; title: string; group: WidgetGroup; blurb: string }[] = [
  { type: "order-ticket", title: "Order ticket", group: "Place trades", blurb: "Long, short, Yes, No" },
  { type: "complex-orders", title: "Complex orders", group: "Place trades", blurb: "Bracket entry, OCO exit (TP/SL)" },
  { type: "dom", title: "DOM", group: "Place trades", blurb: "Price ladder, click to place" },
  { type: "algos", title: "Algos", group: "Place trades", blurb: "TWAP, Chase, Swarm: pause, resume, cancel" },
  { type: "chart", title: "Chart", group: "Market data", blurb: "Candles, volume, indicators" },
  { type: "orderbook", title: "Orderbook", group: "Market data", blurb: "Per venue or merged ladder" },
  { type: "trades", title: "Trades tape", group: "Market data", blurb: "Recent fills" },
  { type: "market", title: "Market", group: "Market data", blurb: "Price, mark, index, OI, funding" },
  { type: "market-header", title: "Market header", group: "Market data", blurb: "Price, 24h change, funding" },
  { type: "aggr", title: "Aggr", group: "Market data", blurb: "Buy vs sell volume over time" },
  { type: "tickers", title: "Tickers", group: "Market data", blurb: "Scrolling price bar" },
  { type: "funding", title: "Funding compare", group: "Market data", blurb: "Funding APR across venues" },
  { type: "funding-arb", title: "Funding arb", group: "Market data", blurb: "Pacifica vs Phoenix funding spread, open hedged pairs" },
  { type: "oi", title: "OI / Long-short", group: "Market data", blurb: "Open interest and skew" },
  { type: "liquidations", title: "Liquidations feed", group: "Market data", blurb: "Live liquidations" },
  { type: "watchlist", title: "Watchlist", group: "Market data", blurb: "Click a row to drive a link group" },
  { type: "screener", title: "Screener", group: "Market data", blurb: "All markets, sort and filter" },
  { type: "event-card", title: "Event card", group: "Market data", blurb: "Outcomes, odds, quick buy" },
  { type: "event-explorer", title: "Event explorer", group: "Market data", blurb: "Search prediction events" },
  { type: "news", title: "News feed", group: "Market data", blurb: "Filtered by linked coin" },
  { type: "calendar", title: "Calendar", group: "Market data", blurb: "Unlocks, macro, resolutions" },
  { type: "positions", title: "Positions", group: "Your activity", blurb: "All venues, one table" },
  { type: "open-orders", title: "Open orders", group: "Your activity", blurb: "Cancel resting orders" },
  { type: "fills", title: "Fills / PnL", group: "Your activity", blurb: "History and realized PnL" },
  { type: "balances", title: "Balances", group: "Your activity", blurb: "Per venue and unified total" },
  { type: "margin", title: "Margin", group: "Your activity", blurb: "Usage and health per venue" },
  { type: "activity", title: "Activity", group: "Your activity", blurb: "Trades and order events" },
  { type: "cli", title: "CLI", group: "Tools", blurb: "Type orders: buy, scale, twap, alias" },
  { type: "trollbox", title: "Trollbox", group: "Tools", blurb: "Chat" },
];
