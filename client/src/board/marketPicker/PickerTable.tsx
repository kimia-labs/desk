import { useEffect, useRef, type ReactNode } from "react";
import { IconArrowDown, IconArrowUp, IconStar, IconStarFilled } from "@tabler/icons-react";
import { CoinIcon } from "@/components/market";
import { iconOf, isVenueSpot } from "@/lib/venueSpot";
import { formatCents, formatCompactUsd, formatNumber, formatPct } from "@/lib/format";
import { cn } from "@/lib/utils";
import { VENUE_LABEL, type Market, type MarketKind, type MarketRef } from "@/model";
import { changeAbs, type PickerRow, type Sort, type SortKey } from "./pickerRows";

type Column = { key: SortKey; label: string };
export type PickerView = "perps" | "spot" | "predictions";

const COLUMNS: Record<PickerView, Column[]> = {
  perps: [
    { key: "market", label: "Market" },
    { key: "last", label: "Last Price" },
    { key: "change", label: "24h Change" },
    { key: "funding", label: "8h Funding" },
    { key: "volume", label: "Volume" },
    { key: "oi", label: "Open Interest" },
  ],
  spot: [
    { key: "market", label: "Market" },
    { key: "last", label: "Last Price" },
    { key: "change", label: "24h Change" },
    { key: "volume", label: "Volume" },
  ],
  // Jupiter has no 24h change, funding or OI: only what it reports
  predictions: [
    { key: "market", label: "Market" },
    { key: "last", label: "Yes" },
    { key: "volume", label: "Event volume" },
    { key: "ends", label: "Ends" },
  ],
};
/** Stats a kind doesn't have, left blank (not "—") in the mixed view. */
const MISSING: Record<MarketKind, SortKey[]> = { perp: [], spot: ["funding", "oi"], prediction: ["change", "funding", "oi"] };
const FUNDING_DECIMALS = 4;
const NUM = "px-2 text-right tabular-nums whitespace-nowrap";
const NONE = "—";
const MINUS = "−";

export type Support = (market: Market) => true | string;

/** true, or why the widget can't show this row (merged rows are offered only when supported). */
export const rowSupport = (row: PickerRow, supports?: Support) => (row.market && supports ? supports(row.market) : true);

type Props = {
  rows: PickerRow[];
  view: PickerView;
  sort: Sort;
  onSort: (key: SortKey) => void;
  highlighted: number;
  onHighlight: (index: number) => void;
  current?: MarketRef;
  supports?: Support;
  favorites: string[];
  onToggleFavorite: (key: string) => void;
  onPick: (row: PickerRow) => void;
};

export function PickerTable({ rows, view, sort, onSort, highlighted, onHighlight, current, supports, favorites, onToggleFavorite, onPick }: Props) {
  const columns = COLUMNS[view];
  const body = useRef<HTMLTableSectionElement>(null);
  useEffect(() => {
    body.current?.querySelector(`[data-index="${highlighted}"]`)?.scrollIntoView({ block: "nearest" });
  }, [highlighted]);

  return (
    <table className="w-full text-[12px]">
      <thead className="sticky top-0 z-10 bg-popover">
        <tr className="border-b border-line">
          {columns.map((c) => (
            <SortHeader key={c.key} column={c} sort={sort} onSort={onSort} />
          ))}
        </tr>
      </thead>
      <tbody ref={body}>
        {rows.map((row, i) => (
          <MarketRow
            key={row.key}
            row={row}
            columns={columns}
            index={i}
            support={rowSupport(row, supports)}
            active={i === highlighted}
            current={current?.venue === row.ref.venue && current.symbol === row.ref.symbol}
            favorite={favorites.includes(row.key)}
            onHighlight={onHighlight}
            onToggleFavorite={onToggleFavorite}
            onPick={onPick}
          />
        ))}
      </tbody>
    </table>
  );
}

type HeaderProps = { column: Column; sort: Sort; onSort: (key: SortKey) => void };

function SortHeader({ column, sort, onSort }: HeaderProps) {
  const sorted = sort?.key === column.key;
  const Arrow = sort?.desc ? IconArrowDown : IconArrowUp;
  return (
    <th
      aria-sort={sorted ? (sort.desc ? "descending" : "ascending") : undefined}
      className={cn("px-2 py-1.5 font-normal whitespace-nowrap text-muted-foreground", column.key === "market" ? "text-left" : "text-right")}
    >
      <button type="button" tabIndex={-1} onClick={() => onSort(column.key)} className="inline-flex items-center gap-0.5 hover:text-foreground">
        {column.label}
        {sorted && <Arrow className="h-3 w-3" aria-hidden />}
      </button>
    </th>
  );
}

type RowProps = {
  row: PickerRow;
  columns: Column[];
  index: number;
  support: true | string;
  active: boolean;
  current: boolean;
  favorite: boolean;
  onHighlight: (index: number) => void;
  onToggleFavorite: (key: string) => void;
  onPick: (row: PickerRow) => void;
};

function MarketRow({ row, columns, index, support, active, current, favorite, onHighlight, onToggleFavorite, onPick }: RowProps) {
  const disabled = support !== true;
  return (
    <tr
      data-index={index}
      aria-selected={active}
      aria-disabled={disabled}
      title={disabled ? support : undefined}
      onMouseMove={() => !active && onHighlight(index)}
      onClick={() => !disabled && onPick(row)}
      className={cn("h-[var(--row-h)] cursor-pointer", active && "bg-panel-2", current && "font-semibold", disabled && "cursor-default opacity-50")}
    >
      <td className="px-2">
        <MarketCell row={row} favorite={favorite} reason={disabled ? support : undefined} onToggleFavorite={onToggleFavorite} />
      </td>
      {columns.slice(1).map((c) => (
        <td key={c.key} className={NUM}>
          {statCell(row, c.key)}
        </td>
      ))}
    </tr>
  );
}

function statCell(row: PickerRow, key: SortKey): ReactNode {
  const { market, metrics } = row;
  if (market && MISSING[market.kind].includes(key)) return null;
  if (key === "last") return metrics.last === undefined || !market ? NONE : formatPrice(market, metrics.last);
  if (key === "change")
    return market && metrics.last !== undefined && metrics.change !== undefined ? <Change market={market} last={metrics.last} change={metrics.change} /> : NONE;
  if (key === "funding") return metrics.funding === undefined ? NONE : formatPct(metrics.funding, FUNDING_DECIMALS);
  if (key === "ends") return metrics.ends === undefined ? NONE : formatEndDate(metrics.ends);
  const value = key === "volume" ? metrics.volume : metrics.oi;
  return value === undefined ? NONE : formatCompactUsd(value);
}

const END_DATE = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });
const formatEndDate = (ms: number) => END_DATE.format(ms);

type MarketCellProps = { row: PickerRow; favorite: boolean; reason?: string; onToggleFavorite: (key: string) => void };

function MarketCell({ row, favorite, reason, onToggleFavorite }: MarketCellProps) {
  const { market } = row;
  const Star = favorite ? IconStarFilled : IconStar;
  const toggle = (e: React.MouseEvent) => {
    e.stopPropagation();
    onToggleFavorite(row.key);
  };
  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <button type="button" tabIndex={-1} onClick={toggle} aria-label={favorite ? "Remove favorite" : "Add favorite"} aria-pressed={favorite}>
        <Star className={cn("h-3.5 w-3.5", favorite ? "text-warn" : "text-faint hover:text-foreground")} aria-hidden />
      </button>
      {row.market?.kind !== "prediction" && <CoinIcon {...(market && isVenueSpot(market) ? iconOf(market) : { symbol: market?.kind === "spot" ? market.name : row.symbol, src: market?.image })} size={16} />}
      <span className="max-w-[24ch] truncate">{market?.name ?? `${row.symbol} · Merged`}</span>
      {market?.maxLeverage ? <Tag className="bg-up/15 tabular-nums font-medium text-up">{market.maxLeverage}x</Tag> : null}
      <Tag className="text-faint">{market ? VENUE_LABEL[market.venue].toLowerCase() : "merged"}</Tag>
      {reason && <span className="truncate text-[11px] text-faint">{reason}</span>}
    </div>
  );
}

function Tag({ className, children }: { className?: string; children: React.ReactNode }) {
  return <span className={cn("shrink-0 rounded px-1 text-[10px] leading-4", className)}>{children}</span>;
}

/** Signed abs move / percent, coloured by direction. */
function Change({ market, last, change }: { market: Market; last: number; change: number }) {
  const abs = changeAbs(last, change);
  const sign = abs < 0 ? MINUS : "+";
  return (
    <span className={change >= 0 ? "text-pos" : "text-neg"}>
      {sign}
      {formatPrice(market, Math.abs(abs))} / {formatPct(change)}
    </span>
  );
}

const formatPrice = (market: Market, price: number) => (market.kind === "prediction" ? formatCents(price) : formatNumber(price, market.decimals));
