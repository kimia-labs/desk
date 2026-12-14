import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { IconSearch } from "@tabler/icons-react";
import { toast } from "sonner";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { loadSpot, tickerSub, useSubs } from "@/data/connect";
import { source, toErrorDto } from "@/data/source";
import type { Market, MarketKind, MarketRef, SpotHit, Venue } from "@/model";
import { useMarket } from "@/store/market";
import { useSampledTickers } from "@/store/useSampledTickers";
import { PickerTable, rowSupport, type PickerView, type Support } from "./PickerTable";
import { ROWS_PER_PAGE, pickerRows, type Category, type PickerRow, type Sort, type SortKey, type VenueFilter } from "./pickerRows";
import { useFavorites } from "./useFavorites";

const VENUE_OPTIONS: { value: VenueFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "pacifica", label: "Pacifica" },
  { value: "phoenix", label: "Phoenix" },
  { value: "jupiter_predict", label: "Jupiter" },
  { value: "solana", label: "Solana" },
];
const CATEGORIES: { value: Category; label: string }[] = [
  { value: "all", label: "All" },
  { value: "perps", label: "Perps" },
  { value: "spot", label: "Spot" },
  { value: "predictions", label: "Predictions" },
  { value: "favorites", label: "Favorites" },
];
// ⌘K is the global command palette (shell/useShortcuts), so the hint points there instead of "Open".
const KEY_HINTS: [string, string][] = [
  ["⌘K", "Palette"],
  ["↑↓", "Navigate"],
  ["Enter", "Select"],
  ["⌘S", "Favorite"],
  ["Esc", "Close"],
];

type Props = {
  value?: MarketRef;
  onSelect: (ref: MarketRef) => void;
  /** true or a reason string shown greyed (UI.md §3) */
  supports?: Support;
  allowsMerged?: boolean;
  /** the widget only takes this kind: other markets, tabs and venues are hidden */
  onlyKind?: MarketKind;
  children: ReactNode;
};

const KIND_CATEGORY: Record<MarketKind, Category> = { perp: "perps", prediction: "predictions", spot: "spot" };
const SEARCH_MIN_CHARS = 2;
const SEARCH_DEBOUNCE_MS = 300;

/** Market search table: venues of a coin side by side, live stats, favorites, keyboard driven. */
export function MarketPicker({ value, onSelect, supports, allowsMerged, onlyKind, children }: Props) {
  const [open, setOpen] = useState(false);

  const pick = (ref: MarketRef) => {
    onSelect(ref);
    setOpen(false);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{children}</PopoverTrigger>
      <PopoverContent align="start" className="w-[760px] max-w-[calc(100vw-2rem)] gap-0 overflow-hidden p-0">
        {open && <PickerBody value={value} onPick={pick} supports={supports} allowsMerged={allowsMerged} onlyKind={onlyKind} />}
      </PopoverContent>
    </Popover>
  );
}

type BodyProps = Pick<Props, "value" | "supports" | "allowsMerged" | "onlyKind"> & { onPick: (ref: MarketRef) => void };

/** Tabs and venue chips that make sense for the widget: all of them, or just its kind's. */
function scopeOptions(markets: Market[], onlyKind?: MarketKind) {
  if (!onlyKind) return { categories: CATEGORIES, venues: VENUE_OPTIONS };
  const kindVenues = new Set(markets.filter((m) => m.kind === onlyKind).map((m) => m.venue));
  const categories = CATEGORIES.filter((c) => c.value === KIND_CATEGORY[onlyKind] || c.value === "favorites");
  // a single venue needs no switch
  const venues = kindVenues.size > 1 ? VENUE_OPTIONS.filter((o) => o.value === "all" || kindVenues.has(o.value as Venue)) : [];
  return { categories, venues };
}

/** Mounted only while open, so filters, sort and paging reset on every open (and tickers stop sampling on close). */
function PickerBody({ value, onPick, supports, allowsMerged, onlyKind }: BodyProps) {
  const [query, setQuery] = useState("");
  const [venue, setVenue] = useState<VenueFilter>("all");
  const [category, setCategory] = useState<Category>(onlyKind ? KIND_CATEGORY[onlyKind] : "all");
  const [sort, setSort] = useState<Sort>(null);
  const [pages, setPages] = useState(1);
  const [highlighted, setHighlighted] = useState(0);
  const markets = useMarket((s) => s.markets);
  const events = useMarket((s) => s.events);
  const tickers = useSampledTickers();
  const { favorites, toggle } = useFavorites();

  const { categories, venues } = scopeOptions(markets, onlyKind);
  const view: PickerView = onlyKind === "prediction" || category === "predictions" ? "predictions" : onlyKind === "spot" || category === "spot" ? "spot" : "perps";
  const wantsSpot = (!onlyKind || onlyKind === "spot") && (category === "all" || category === "spot") && (venue === "all" || venue === "solana");
  const spotHits = useSpotHits(wantsSpot ? query : "");
  const rows = pickerRows({ markets, tickers, venue, category, query, favorites, sort, allowsMerged, events, onlyKind, spotHits });
  const visible = rows.slice(0, pages * ROWS_PER_PAGE);
  const hasMore = rows.length > visible.length;
  const active = Math.min(highlighted, visible.length - 1);
  // unlisted search hits have no ticker until picked
  useSubs(visible.flatMap((r) => (r.market && markets.includes(r.market) ? [tickerSub(r.market)] : [])));

  const search = useRef<HTMLInputElement>(null);
  // Radix tabs focus themselves on mousedown; take focus back so typing and arrows keep working.
  const changeView = <T,>(apply: (next: T) => void) => (next: T) => {
    apply(next);
    setPages(1);
    setHighlighted(0);
    search.current?.focus();
  };
  const sortBy = changeView((key: SortKey) => setSort(sort?.key === key ? { key, desc: !sort.desc } : { key, desc: key !== "market" }));
  const choose = (row?: PickerRow) => {
    if (!row || rowSupport(row, supports) !== true) return;
    if (row.ref.venue !== "solana") return onPick(row.ref);
    const ref = row.ref;
    loadSpot(ref.symbol).then(
      () => onPick(ref),
      (e: unknown) => toast.error(`Could not load token: ${toErrorDto(e).message}`),
    );
  };
  const move = (step: number) => {
    const next = active + step;
    if (next >= visible.length && hasMore) setPages(pages + 1);
    setHighlighted(Math.max(0, Math.min(next, hasMore ? visible.length : visible.length - 1)));
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const command = keyCommand(e);
    if (!command) return;
    e.preventDefault();
    if (command === "down") move(1);
    if (command === "up") move(-1);
    if (command === "select") choose(visible[active]);
    if (command === "favorite" && visible[active]) toggle(visible[active].key);
  };

  return (
    <div onKeyDown={onKeyDown} className="flex h-[min(560px,70vh)] flex-col">
      <div className="flex items-center gap-2 border-b border-line px-3 py-2">
        <IconSearch className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden />
        <input
          ref={search}
          autoFocus
          value={query}
          onChange={(e) => changeView(setQuery)(e.target.value)}
          placeholder="Search markets…"
          aria-label="Search markets"
          className="min-w-0 flex-1 bg-transparent text-[13px] outline-none placeholder:text-muted-foreground"
        />
      </div>
      <div onMouseDown={keepSearchFocus} className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5">
        <Tabs value={category} onValueChange={(v) => changeView(setCategory)(v as Category)}>
          <TabsList variant="line" className="h-7">
            {categories.map((c) => (
              <TabsTrigger key={c.value} value={c.value} className="px-2 text-[12px]">
                {c.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        {venues.length > 0 && (
          <ToggleGroup type="single" size="sm" variant="outline" spacing={0} value={venue} onValueChange={(v) => v && changeView(setVenue)(v as VenueFilter)} aria-label="Venue">
            {venues.map((o) => (
              <ToggleGroupItem key={o.value} value={o.value} className="h-6 px-2 text-[11px]">
                {o.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
      </div>
      <div onMouseDown={keepSearchFocus} className="min-h-0 flex-1 overflow-auto">
        {visible.length === 0 ? (
          <p className="py-8 text-center text-[12px] text-muted-foreground">{category === "favorites" ? "No favorites yet. ⌘S stars the highlighted market." : "No markets match."}</p>
        ) : (
          <PickerTable
            rows={visible}
            view={view}
            sort={sort}
            onSort={sortBy}
            highlighted={active}
            onHighlight={setHighlighted}
            current={value}
            supports={supports}
            favorites={favorites}
            onToggleFavorite={toggle}
            onPick={choose}
          />
        )}
        {hasMore && (
          <button type="button" tabIndex={-1} onClick={() => setPages(pages + 1)} className="w-full py-1.5 text-center text-[12px] text-muted-foreground hover:text-foreground">
            Show more ({rows.length - visible.length} markets)
          </button>
        )}
      </div>
      <KeyHints />
    </div>
  );
}

/** Server token search, debounced; spot tokens aren't listed until picked. */
function useSpotHits(query: string): SpotHit[] {
  const [hits, setHits] = useState<SpotHit[]>([]);
  useEffect(() => {
    const q = query.trim();
    if (q.length < SEARCH_MIN_CHARS) return setHits([]);
    let alive = true;
    const timer = setTimeout(() => {
      source.spotSearch(q).then(
        (next) => alive && setHits(next),
        () => alive && setHits([]),
      );
    }, SEARCH_DEBOUNCE_MS);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [query]);
  return hits;
}

/** Clicks on tabs, headers and rows act without taking focus, so typing and arrow keys stay in the search box. */
const keepSearchFocus = (e: MouseEvent) => e.preventDefault();

type KeyCommand ="down" | "up" | "select" | "favorite";

function keyCommand(e: KeyboardEvent): KeyCommand | null {
  if (e.metaKey && e.key.toLowerCase() === "s") return "favorite";
  if (e.key === "ArrowDown") return "down";
  if (e.key === "ArrowUp") return "up";
  if (e.key === "Enter") return "select";
  return null;
}

function KeyHints() {
  return (
    <div className="flex shrink-0 items-center gap-3 border-t border-line px-3 py-1.5 text-[11px] text-muted-foreground">
      {KEY_HINTS.map(([key, label]) => (
        <span key={key} className="inline-flex items-center gap-1">
          <kbd className="rounded bg-panel-2 px-1 font-mono text-[10px] text-foreground">{key}</kbd>
          {label}
        </span>
      ))}
    </div>
  );
}
