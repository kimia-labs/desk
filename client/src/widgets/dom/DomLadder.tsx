import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { cn } from "@/lib/utils";
import type { OpenOrder, OrderSide, Trade } from "@/model";
import { bucketOf, formatCompact, maxRowSize, type DomRow, type OrdersAt } from "./ladder";
import { maxTraded, type Traded } from "./volumeAtPrice";

/** matches the row's h-5 (border included) */
const ROW_PX = 20;
const COLS = "grid grid-cols-[minmax(0,0.8fr)_minmax(0,1.2fr)_minmax(0,0.8fr)_minmax(9ch,auto)_minmax(0,0.8fr)_minmax(0,1.2fr)] divide-x";
const cell = "relative flex h-full min-w-0 items-center px-1.5 outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset";
const gridLine = "border-b border-line/40";

type Side = { book: "bid" | "ask"; traded: keyof Traded; order: OrderSide };
const BID: Side = { book: "bid", traded: "sold", order: "buy" };
const ASK: Side = { book: "ask", traded: "bought", order: "sell" };
const HEADER = { bid: "Bid", ask: "Ask", sold: "Sold", bought: "Bought" };

/** Toward the price column: left-hand cells grow from their right edge. */
type Anchor = "left" | "right";

const BOOK_TONE = {
  bid: { column: "bg-pos/10 hover:bg-pos/20", bar: "bg-pos/45" },
  ask: { column: "bg-neg/10 hover:bg-neg/20", bar: "bg-neg/45" },
};
/** Sold = taker sells (red), bought = taker buys (green); numbers stay grey, secondary to the book. */
const TRADED_TONE = { sold: { bar: "bg-neg/15", outline: "ring-neg" }, bought: { bar: "bg-pos/15", outline: "ring-pos" } };
const LAST_PRICE_FILL: Record<OrderSide, string> = { buy: "bg-pos text-background", sell: "bg-neg text-background" };
const TAKER_COLUMN: Record<OrderSide, keyof Traded> = { buy: "bought", sell: "sold" };

export type LadderProps = {
  rows: DomRow[];
  midIndex: number;
  step: number;
  orders: Map<number, OrdersAt>;
  traded: Map<number, Traded>;
  lastTrade?: Pick<Trade, "price" | "side">;
  flip: boolean;
  autoCenter: boolean;
  /** the pointer is over the rows: they stay where they are */
  held: boolean;
  onHold: (on: boolean) => void;
  /** bumps to re-centre once */
  centreSignal: number;
  fmt: (price: number) => string;
  onManualScroll: () => void;
  onPlace: (side: OrderSide, price: number) => void;
  onCancel: (orders: OpenOrder[], price: number) => void;
};

/** Row index range on screen, so bars scale to what the trader can see. */
function useVisibleRange(scroller: RefObject<HTMLDivElement | null>) {
  const [range, setRange] = useState({ first: 0, last: 0 });
  const measure = () => {
    const el = scroller.current;
    if (!el) return;
    const first = Math.floor(el.scrollTop / ROW_PX);
    const last = Math.ceil((el.scrollTop + el.clientHeight) / ROW_PX);
    setRange((r) => (r.first === first && r.last === last ? r : { first, last }));
  };
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return { range, measure };
}

export function DomLadder(p: LadderProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const { range, measure } = useVisibleRange(scroller);
  const { onHold } = p;
  // no pointerleave comes when the ladder goes away under the pointer (book empty)
  useLayoutEffect(() => () => onHold(false), []);
  const [left, right] = p.flip ? [ASK, BID] : [BID, ASK];
  const midPrice = p.rows[p.midIndex]?.price;
  const lastBucket = p.lastTrade && bucketOf(p.lastTrade.price, p.step);

  const visible = p.rows.slice(range.first, range.last + 1);
  const maxSize = maxRowSize(visible);
  const maxVisibleTraded = maxTraded(visible.map((r) => p.traded.get(bucketOf(r.price, p.step))));

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!p.autoCenter || p.held || !el) return;
    el.scrollTop = p.midIndex * ROW_PX - (el.clientHeight - ROW_PX) / 2;
    measure();
  }, [p.autoCenter, p.held, p.midIndex, midPrice, p.centreSignal]);

  return (
    <div className="flex min-h-0 flex-1 flex-col bg-surface">
      <div className={cn(COLS, "h-5 shrink-0 divide-line border-b border-line bg-panel text-[10px] font-medium uppercase tracking-wide text-muted-foreground [&>span]:grid [&>span]:place-items-center")}>
        <span>Orders</span>
        <span>{HEADER[left.book]}</span>
        <span>{HEADER[left.traded]}</span>
        <span className={p.held ? "text-warn" : undefined} title={p.held ? "Rows stay still while the pointer is over them" : undefined}>
          {p.held ? "Held" : "Price"}
        </span>
        <span>{HEADER[right.traded]}</span>
        <span>{HEADER[right.book]}</span>
      </div>
      <div ref={scroller} onScroll={measure} onWheel={p.onManualScroll} onPointerEnter={() => p.onHold(true)} onPointerLeave={() => p.onHold(false)} className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {p.rows.map((row) => {
          const n = bucketOf(row.price, p.step);
          return (
            <LadderRow
              key={row.price}
              row={row}
              sides={[left, right]}
              lastSide={n === lastBucket ? p.lastTrade?.side : undefined}
              orders={p.orders.get(n)}
              traded={p.traded.get(n)}
              maxSize={maxSize}
              maxTraded={maxVisibleTraded}
              fmt={p.fmt}
              onPlace={p.onPlace}
              onCancel={p.onCancel}
            />
          );
        })}
      </div>
    </div>
  );
}

type RowProps = Pick<LadderProps, "fmt" | "onPlace" | "onCancel"> & {
  row: DomRow;
  sides: [Side, Side];
  /** taker side of the last print, when it printed at this row */
  lastSide?: OrderSide;
  orders?: OrdersAt;
  traded?: Traded;
  maxSize: number;
  maxTraded: number;
};

function LadderRow({ row, sides: [left, right], lastSide, orders, traded, maxSize, maxTraded, fmt, onPlace, onCancel }: RowProps) {
  const price = fmt(row.price);
  const place = (side: Side) => () => onPlace(side.order, row.price);
  const isTakerColumn = (side: Side) => lastSide !== undefined && TAKER_COLUMN[lastSide] === side.traded;
  return (
    <div className={cn(COLS, "h-5 divide-line/50", (row.isBestBid || row.isBestAsk) && "font-semibold", row.isBestAsk && "border-b border-foreground/60")}>
      <OrdersCell orders={orders} price={price} onCancel={() => orders && onCancel(orders.orders, row.price)} />
      <BookCell size={row[left.book]} max={maxSize} side={left} anchor="right" label={placeLabel(left, price)} onClick={place(left)} />
      <TradedCell size={traded?.[left.traded]} max={maxTraded} side={left} anchor="right" outlined={isTakerColumn(left)} />
      <span className={cn("grid place-items-center px-2", gridLine, lastSide ? LAST_PRICE_FILL[lastSide] : "bg-panel/60 text-foreground")}>{price}</span>
      <TradedCell size={traded?.[right.traded]} max={maxTraded} side={right} anchor="left" outlined={isTakerColumn(right)} />
      <BookCell size={row[right.book]} max={maxSize} side={right} anchor="left" label={placeLabel(right, price)} onClick={place(right)} />
    </div>
  );
}

const placeLabel = (side: Side, price: string) => `${side.order === "buy" ? "Buy" : "Sell"} limit at ${price}`;
const justify = (anchor: Anchor) => (anchor === "right" ? "justify-end" : "justify-start");

function SizeBar({ size, max, anchor, className }: { size: number; max: number; anchor: Anchor; className: string }) {
  return <span aria-hidden className={cn("absolute inset-y-0", anchor === "right" ? "right-0" : "left-0", className)} style={{ width: `${max ? Math.min(size / max, 1) * 100 : 0}%` }} />;
}

function OrdersCell({ orders, price, onCancel }: { orders?: OrdersAt; price: string; onCancel: () => void }) {
  if (!orders) return <span className={gridLine} />;
  return (
    <button type="button" aria-label={`Cancel own orders at ${price}`} title="Click to cancel" onClick={onCancel} className={cn(cell, gridLine, "justify-center gap-1 bg-primary/20 hover:bg-primary/35")}>
      {orders.buy > 0 && <span className="text-pos">{formatCompact(orders.buy)}</span>}
      {orders.sell > 0 && <span className="text-neg">{formatCompact(orders.sell)}</span>}
    </button>
  );
}

type BookCellProps = { size?: number; max: number; side: Side; anchor: Anchor; label: string; onClick: () => void };

/** Column tint on every row; no row lines so bars stack into a solid profile. */
function BookCell({ size, max, side, anchor, label, onClick }: BookCellProps) {
  const tone = BOOK_TONE[side.book];
  return (
    <button type="button" aria-label={label} onClick={onClick} className={cn(cell, "text-foreground", tone.column, justify(anchor))}>
      {size !== undefined && (
        <>
          <SizeBar size={size} max={max} anchor={anchor} className={tone.bar} />
          <span className="relative">{formatCompact(size)}</span>
        </>
      )}
    </button>
  );
}

function TradedCell({ size, max, side, anchor, outlined }: { size?: number; max: number; side: Side; anchor: Anchor; outlined: boolean }) {
  const tone = TRADED_TONE[side.traded];
  return (
    <span className={cn(cell, gridLine, "font-normal text-muted-foreground", justify(anchor), outlined && cn("ring-1 ring-inset", tone.outline))}>
      {size ? (
        <>
          <SizeBar size={size} max={max} anchor={anchor} className={tone.bar} />
          <span className="relative truncate">{formatCompact(size)}</span>
        </>
      ) : null}
    </span>
  );
}
