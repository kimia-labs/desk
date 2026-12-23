import { useLayoutEffect, useRef, useState, type Ref, type RefObject } from "react";
import { VenueLogo } from "@/components/market";
import { cn } from "@/lib/utils";
import { formatCents, formatNumber } from "@/lib/format";
import { VENUE_LABEL, type Market } from "@/model";
import { holdRows, last, type Row } from "./book";

/** Book price text: cents for predictions, the market's decimals otherwise. */
export function bookPriceFormatter(market: Market) {
  return (p: number) => (market.kind === "prediction" ? formatCents(p) : formatNumber(p, market.decimals));
}

/** Base-unit size decimals: coarse-priced coins get more size precision. */
export function sizeDecimals(m: Market) {
  if (m.kind === "prediction") return 0;
  return m.decimals >= 3 ? 0 : m.decimals === 1 ? 4 : 2;
}

export type LadderProps = {
  bids: Row[];
  asks: Row[];
  merged: boolean;
  fmt: (p: number) => string;
  fmtSize: (n: number) => string;
  onPick: (row: Row) => void;
};

/** Each half scrolls on its own; wheel stays inside the book instead of scrolling the board. */
const HALF = "min-h-0 flex-1 overflow-y-auto overscroll-contain";
const MERGED_COLS = "grid-cols-[1fr_1fr_1fr_2.25rem]";
/** LadderRow height (h-5). */
const ROW_PX = 20;

/** Give it a `key` per market and price step: held rows belong to one of them. */
export function Ladder({ bids: liveBids, asks: liveAsks, merged, fmt, fmtSize, onPick }: LadderProps) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const spreadRef = useRef<HTMLDivElement>(null);
  const halfPx = useWholeRowHalf(bodyRef, spreadRef);
  const [held, setHeld] = useState<{ bids: Row[]; asks: Row[] } | null>(null);
  const bids = held ? holdRows(held.bids, liveBids) : liveBids;
  const asks = held ? holdRows(held.asks, liveAsks) : liveAsks;
  const max = Math.max(last(bids)?.total ?? 0, last(asks)?.total ?? 0);
  const cols = merged ? MERGED_COLS : "grid-cols-3";
  const row = (r: Row, side: "ask" | "bid") => (
    <LadderRow key={r.price} row={r} side={side} max={max} cols={cols} merged={merged} fmt={fmt} fmtSize={fmtSize} onPick={onPick} />
  );
  // whole rows per half, the spread centred between them; any leftover pixels pad above and below
  const half = halfPx === undefined ? HALF : cn(HALF, "flex-none");
  const halfStyle = halfPx === undefined ? undefined : { height: halfPx };

  return (
    <div className="flex min-h-0 flex-1 flex-col tabular-nums text-[12px]">
      <div className={cn("grid shrink-0 px-3 py-1.5 font-sans text-[11px] text-muted-foreground", cols)}>
        <span className={held ? "text-warn" : undefined} title={held ? "Rows stay still while the pointer is over them" : undefined}>
          {held ? "Price held" : "Price"}
        </span>
        <span className="text-right">Size</span>
        <span className="text-right">Total</span>
        {merged ? <span className="sr-only">Venues</span> : null}
      </div>
      <div ref={bodyRef} onPointerEnter={() => setHeld({ bids: liveBids, asks: liveAsks })} onPointerLeave={() => setHeld(null)} className="flex min-h-0 flex-1 flex-col justify-center">
        {/* column-reverse: best ask sits on the spread and the scroll starts there; scroll up for deeper asks */}
        <div className={cn(half, "flex flex-col-reverse")} style={halfStyle}>
          {asks.map((r) => row(r, "ask"))}
        </div>
        <SpreadRow ref={spreadRef} bid={liveBids[0]?.price} ask={liveAsks[0]?.price} fmt={fmt} />
        <div className={half} style={halfStyle}>
          {bids.map((r) => row(r, "bid"))}
        </div>
      </div>
    </div>
  );
}

/** Height of each half snapped down to whole rows, so neither edge shows a cut-off row. */
function useWholeRowHalf(body: RefObject<HTMLDivElement | null>, spread: RefObject<HTMLDivElement | null>) {
  const [halfPx, setHalfPx] = useState<number>();
  useLayoutEffect(() => {
    const el = body.current;
    if (!el) return;
    const measure = () => {
      const free = el.clientHeight - (spread.current?.offsetHeight ?? 0);
      setHalfPx(Math.max(1, Math.floor(free / 2 / ROW_PX)) * ROW_PX);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [body, spread]);
  return halfPx;
}

type RowProps = Omit<LadderProps, "bids" | "asks"> & { row: Row; side: "ask" | "bid"; max: number; cols: string };

function LadderRow({ row, side, max, cols, merged, fmt, fmtSize, onPick }: RowProps) {
  const venueNames = row.venues.map((v) => VENUE_LABEL[v]).join(" and ");
  const label = `${side === "ask" ? "Ask" : "Bid"} ${fmt(row.price)}${merged ? ` on ${venueNames}` : ""}, set ticket price`;
  return (
    <button
      type="button"
      aria-label={label}
      onClick={() => onPick(row)}
      className={cn("relative grid h-5 w-full shrink-0 items-center px-3 text-left outline-none hover:bg-panel-2 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset", cols)}
    >
      <span
        aria-hidden
        className={cn("absolute inset-y-0 right-0", side === "ask" ? "bg-neg/10" : "bg-pos/10")}
        style={{ width: `${max ? (row.total / max) * 100 : 0}%` }}
      />
      <span className={cn("relative", side === "ask" ? "text-neg" : "text-pos")}>{fmt(row.price)}</span>
      <span className="relative text-right">{fmtSize(row.size)}</span>
      <span className="relative text-right text-muted-foreground">{fmtSize(row.total)}</span>
      {merged ? (
        <span aria-hidden className="relative flex justify-end -space-x-1">
          {row.venues.map((v) => (
            <VenueLogo key={v} venue={v} size={12} />
          ))}
        </span>
      ) : null}
    </button>
  );
}

/** Merged books can cross (one venue's bid above another's ask): say so instead of a negative spread. */
function SpreadRow({ ref, bid, ask, fmt }: { ref?: Ref<HTMLDivElement>; bid?: number; ask?: number; fmt: (p: number) => string }) {
  const isCrossed = bid !== undefined && ask !== undefined && bid > ask;
  return (
    <div ref={ref} className={cn("shrink-0 border-y border-line px-3 py-1 font-sans text-[11px]", isCrossed ? "text-warn" : "text-muted-foreground")}>
      {spreadText(bid, ask, fmt)}
    </div>
  );
}

function spreadText(bid: number | undefined, ask: number | undefined, fmt: (p: number) => string) {
  if (bid === undefined || ask === undefined) return "Spread —";
  const pct = formatNumber((Math.abs(ask - bid) / ((ask + bid) / 2)) * 100, 2);
  if (bid > ask) return `Crossed by ${fmt(bid - ask)} (${pct}%) · venues disagree`;
  return `Spread ${fmt(ask - bid)} (${pct}%)`;
}
