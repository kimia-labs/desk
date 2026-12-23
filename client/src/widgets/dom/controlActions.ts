import { toast } from "sonner";
import { asksFirst, cancelAllOrders, closePosition, plural, reversePosition } from "@/lib/tradeActions";
import type { Book, Market, OpenOrder, OrderSide, Position } from "@/model";
import { useSettings } from "@/store/settings";
import type { DomFlags, DomOrder } from "./actions";
import { cancelOrders } from "./cancel";
import type { ConfirmRequest } from "./useClickTrader";

export type DomAction = "flatten" | "reverse" | "cancelAsk" | "cancelBid" | "cancelAll" | "mktBuy" | "mktSell" | "bestBid" | "bestAsk";

type Trader = { place: (order: DomOrder, referencePrice: number) => void; run: (action: () => Promise<unknown>) => Promise<void> };

export type ActionContext = {
  market: Market;
  trader: Trader;
  confirm: (r: ConfirmRequest) => void;
  size: number;
  flags: DomFlags;
  /** The live book, never the frozen or grouped rows on screen: those are old prices, or a step off the real best. */
  book?: Book;
  position?: Position;
  /** own resting orders on this market */
  orders: OpenOrder[];
};

const SIDE_WORD: Record<OrderSide, string> = { buy: "bid", sell: "ask" };

/** Button handlers: destructive multi-order actions confirm first (like Positions / hotkeys) unless that is turned off. */
export function controlActions(ctx: ActionContext): Record<DomAction, () => void> {
  const { market, trader, size, flags } = ctx;
  const asks = () => (ctx.position && asksFirst(ctx.position)) || useSettings.getState().confirmActions;
  const confirm = (r: ConfirmRequest) => (asks() ? ctx.confirm(r) : r.onConfirm());
  const [bestBid, bestAsk] = [ctx.book?.bids[0]?.price, ctx.book?.asks[0]?.price];

  const withPosition = (run: (p: Position) => void) => () => {
    if (!ctx.position) return void toast.info(`No open ${market.name} position`);
    run(ctx.position);
  };

  const flatten = withPosition((p) =>
    confirm({
      title: `Flatten ${market.name} ${p.side}?`,
      description: "Reduce-only market close of the whole position.",
      confirmLabel: "Flatten",
      onConfirm: () => void trader.run(() => closePosition(p, 1, "ladder")),
    }),
  );

  const reverse = withPosition((p) =>
    confirm({
      title: `Reverse ${market.name} ${p.side}?`,
      description: `Closes at market, then opens the same size ${p.side === "long" ? "short" : "long"} once the close fills.`,
      confirmLabel: "Reverse",
      onConfirm: () => void trader.run(() => reversePosition(p, "ladder")),
    }),
  );

  const cancelSide = (side: OrderSide) => () => {
    const orders = ctx.orders.filter((o) => o.side === side);
    if (orders.length === 0) return void toast.info(`No ${market.symbol} ${SIDE_WORD[side]}s to cancel`);
    const reason = `Cancel ${plural(orders.length, `${market.symbol} ${SIDE_WORD[side]}`)}`;
    confirm({ title: `${reason}?`, description: "Every own resting order on this side.", confirmLabel: "Cancel orders", onConfirm: () => void trader.run(() => cancelOrders(orders, reason)) });
  };

  const cancelAll = () => {
    if (ctx.orders.length === 0) return void toast.info(`No open ${market.symbol} orders`);
    confirm({
      title: `Cancel ${plural(ctx.orders.length, `${market.symbol} order`)}?`,
      description: "Every open order on this market, and TWAPs the venue runs. TP/SL orders stay.",
      confirmLabel: "Cancel orders",
      onConfirm: () => void trader.run(() => cancelAllOrders([market.venue], market.symbol, "ladder")),
    });
  };

  const atMarket = (side: OrderSide) => () => {
    const reference = side === "buy" ? bestAsk : bestBid;
    if (reference === undefined) return void toast.info("Waiting for the book");
    trader.place({ side, size, reduce: flags.reduce, post: false }, reference);
  };

  const atBest = (side: OrderSide) => () => {
    const price = side === "buy" ? bestBid : bestAsk;
    if (price === undefined) return void toast.info("Waiting for the book");
    trader.place({ side, size, price, ...flags }, price);
  };

  return {
    flatten,
    reverse,
    cancelAsk: cancelSide("sell"),
    cancelBid: cancelSide("buy"),
    cancelAll,
    mktBuy: atMarket("buy"),
    mktSell: atMarket("sell"),
    bestBid: atBest("buy"),
    bestAsk: atBest("sell"),
  };
}
