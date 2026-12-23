import { useState } from "react";
import { ConfirmDialog } from "@/components/ConfirmDialog";
import { formatNumber } from "@/lib/format";
import type { Book, Market, OpenOrder, OrderSide, Trade } from "@/model";
import { useSubs } from "@/data/connect";
import { useAccount } from "@/store/account";
import { useBoards } from "@/store/boards";
import { useMarket } from "@/store/market";
import { availableFor } from "@/lib/trading";
import { groupLevels } from "@/widgets/orderbook/book";
import { lotSize, ownOrders, perpPosition, signedSize } from "./actions";
import { cancelOrders } from "./cancel";
import { lotsFor, type DomConfig, type LotSize } from "./config";
import { controlActions } from "./controlActions";
import { DomControls } from "./DomControls";
import { DomFooter } from "./DomFooter";
import { DomLadder } from "./DomLadder";
import { buildLadder, ordersByBucket, rangeOf, type HeldRange } from "./ladder";
import { useClickTrader, type ConfirmRequest } from "./useClickTrader";
import { foldTrades, startSession, tradedByBucket, type TradeSession } from "./volumeAtPrice";

const BOOK_DEPTH = 50;
const NO_ORDERS: OpenOrder[] = [];

/** What the ladder draws; frozen = a copy taken when Freeze was pressed. */
type Feed = { book?: Book; session: TradeSession; lastTrade?: Trade };

/** Traded volume since mount: folds each new store window in (dedupe in foldTrades). */
function useTradeSession(trades: Trade[] | undefined) {
  const [session, setSession] = useState(() => startSession(Date.now()));
  const [folded, setFolded] = useState<Trade[] | undefined>(undefined);
  if (trades && trades !== folded) {
    setFolded(trades);
    setSession((s) => foldTrades(s, trades));
  }
  return { session, reset: () => setSession(startSession(Date.now())) };
}

function useOwnAccount(market: Market) {
  const desk = useAccount((s) => s.desk);
  const venue = desk?.venues.find((v) => v.venue === market.venue);
  return {
    orders: venue ? ownOrders(venue.openOrders, market) : NO_ORDERS,
    position: venue ? perpPosition(venue.positions, market) : undefined,
    availableUsd: availableFor(venue, market.symbol),
  };
}

function useConfirm() {
  const [state, setState] = useState<{ request: ConfirmRequest | null; open: boolean }>({ request: null, open: false });
  const ask = (request: ConfirmRequest) => setState({ request, open: true });
  const dialog = (
    <ConfirmDialog
      open={state.open}
      onOpenChange={(open) => setState((s) => ({ ...s, open }))}
      title={state.request?.title ?? ""}
      description={state.request?.description ?? ""}
      confirmLabel={state.request?.confirmLabel ?? ""}
      onConfirm={() => state.request?.onConfirm()}
      focusConfirm
    />
  );
  return { ask, dialog };
}

export function Dom({ id, config, market }: { id: string; config: DomConfig; market: Market }) {
  useSubs([
    { type: "book", venue: market.venue, symbol: market.symbol, depth: BOOK_DEPTH },
    { type: "trades", venue: market.venue, symbol: market.symbol },
  ]);
  const book = useMarket((s) => s.books[market.id]);
  const trades = useMarket((s) => s.trades[market.id]);
  const { session, reset } = useTradeSession(trades);
  const account = useOwnAccount(market);
  const confirm = useConfirm();
  const trader = useClickTrader(id, market, confirm.ask);
  const [frozen, setFrozen] = useState<Feed | null>(null);
  const [held, setHeld] = useState<HeldRange | null>(null);
  const [centreSignal, setCentreSignal] = useState(0);

  const shown = frozen ?? { book, session, lastTrade: trades?.[0] };
  const step = market.tick * config.grouping;
  const bids = groupLevels(shown.book?.bids ?? [], step, false);
  const asks = groupLevels(shown.book?.asks ?? [], step, true);
  const { rows, midIndex } = buildLadder(bids, asks, step, held);
  const lots = lotsFor(config, market);
  const size = lotSize(lots.lots, lots.multiplier, market);
  const flags = { post: config.post, reduce: config.reduce };

  const patch = (p: Partial<DomConfig>) => useBoards.getState().updateWidget(id, { config: { ...config, ...p } });
  const patchLots = (p: Partial<LotSize>) => patch({ sizes: { ...config.sizes, [market.id]: { ...lots, ...p } } });
  const centre = () => {
    patch({ autoCenter: true });
    setCentreSignal((n) => n + 1);
  };
  const refresh = () => {
    reset();
    setFrozen(null);
    centre();
  };
  const toggleFreeze = () => setFrozen((f) => (f ? null : { book, session, lastTrade: trades?.[0] }));
  const fmt = (p: number) => formatNumber(p, market.decimals);

  const actions = controlActions({ market, trader, confirm: confirm.ask, size, flags, book, ...account });
  const place = (side: OrderSide, price: number) => trader.place({ side, size, price, ...flags }, price);
  const cancelAt = (orders: OpenOrder[], price: number) => void trader.run(() => cancelOrders(orders, `Cancel ${market.symbol} orders @ ${fmt(price)}`));

  return (
    <div className="flex h-full flex-col tabular-nums text-[11px]">
      <DomControls
        config={config}
        patch={patch}
        lots={lots}
        patchLots={patchLots}
        size={size}
        market={market}
        frozen={frozen !== null}
        flight={trader.flight}
        refreshing={trader.refreshing}
        onAction={(a) => actions[a]()}
        onCentre={centre}
        onRefresh={refresh}
        onFreeze={toggleFreeze}
        onCheck={() => void trader.check()}
      />
      {rows.length === 0 ? (
        <p className="flex flex-1 items-center justify-center font-sans text-[12px] text-muted-foreground">No orders on the book.</p>
      ) : (
        <DomLadder
          rows={rows}
          midIndex={midIndex}
          step={step}
          orders={ordersByBucket(account.orders, step)}
          traded={tradedByBucket(shown.session.byPrice, step)}
          lastTrade={shown.lastTrade}
          flip={config.flip}
          autoCenter={config.autoCenter}
          held={held !== null}
          onHold={(on) => setHeld(on ? rangeOf(rows, step) : null)}
          centreSignal={centreSignal}
          fmt={fmt}
          onManualScroll={() => config.autoCenter && patch({ autoCenter: false })}
          onPlace={place}
          onCancel={cancelAt}
        />
      )}
      <DomFooter
        position={signedSize(account.position)}
        orders={account.orders.length}
        session={shown.session}
        decimals={market.decimals}
        maxLeverage={market.maxLeverage}
        availableUsd={account.availableUsd}
      />
      {confirm.dialog}
    </div>
  );
}
