import { isToken } from "@/lib/venueSpot";
import type { Market, MarketKind, MarketRef, PredictionEvent, SpotHit, Ticker, Venue } from "@/model";
import { VENUES, searchMarkets } from "@/store/market";

export type VenueFilter = Venue | "all";
export type Category = "all" | "perps" | "spot" | "predictions" | "favorites";
export type SortKey = "market" | "last" | "change" | "funding" | "volume" | "oi" | "ends";
/** null = default order: search rank while typing, else coins by volume. */
export type Sort = { key: SortKey; desc: boolean } | null;
export type Metrics = Partial<Record<Exclude<SortKey, "market">, number>>;

/** One table row: a venue market, or the coin's merged book (`market` absent). `event` for predictions. */
export type PickerRow = { key: string; symbol: string; ref: MarketRef; market?: Market; event?: PredictionEvent; metrics: Metrics };

export const ROWS_PER_PAGE = 40;
const FUNDING_HOURS = 8;

/** Widgets for spot show token data by mint, which only Solana tokens have. */
export const fitsKind = (m: Market, onlyKind?: MarketKind) => !onlyKind || (onlyKind === "spot" ? isToken(m) : m.kind === onlyKind);

type RowsInput = {
  markets: Market[];
  tickers: Record<string, Ticker>;
  venue: VenueFilter;
  category: Category;
  query: string;
  favorites: string[];
  sort: Sort;
  allowsMerged?: boolean;
  events?: PredictionEvent[];
  /** the widget only takes this kind: other markets are left out entirely, not greyed */
  onlyKind?: MarketKind;
  /** server token search for the query */
  spotHits?: SpotHit[];
};

/** Filter (kind, venue, category), rank by search, group by coin, order, then keep favorites when asked. */
export function pickerRows(input: RowsInput): PickerRow[] {
  const shown = (m: Market) => fitsKind(m, input.onlyKind) && inVenue(m, input.venue) && inCategory(m, input.category);
  const ranked = searchMarkets(input.markets.filter(shown), input.query, Infinity);
  const groups = [...bySymbol(ranked).values()].map((members) => groupRows(members, input));
  const listed = new Set(input.markets.map((m) => m.id));
  // the server already matched these; listing waits for the pick
  const found = (input.spotHits ?? []).map(hitRow).filter((r) => !listed.has(r.key) && shown(r.market));
  const rows = [...orderRows(groups, input.sort, Boolean(input.query.trim())), ...found];
  if (input.category !== "favorites") return rows;
  const favorites = new Set(input.favorites);
  return rows.filter((r) => favorites.has(r.key));
}

/** Hourly funding as an 8h rate. */
export const funding8h = (hourly: number) => hourly * FUNDING_HOURS;

const inVenue = (m: Market, venue: VenueFilter) => venue === "all" || m.venue === venue;

function inCategory(m: Market, category: Category) {
  if (category === "perps") return m.kind === "perp";
  if (category === "spot") return m.kind === "spot";
  if (category === "predictions") return m.kind === "prediction";
  return true;
}

function bySymbol(markets: Market[]): Map<string, Market[]> {
  const groups = new Map<string, Market[]>();
  for (const m of markets) groups.set(m.symbol, [...(groups.get(m.symbol) ?? []), m]);
  return groups;
}

const byVenueOrder = (a: Market, b: Market) => VENUES.indexOf(a.venue) - VENUES.indexOf(b.venue);

function groupRows(members: Market[], { tickers, venue, allowsMerged, events = [] }: RowsInput): PickerRow[] {
  const rows = [...members]
    .sort(byVenueOrder)
    .map((m) => (m.kind === "prediction" ? predictionRow(m, tickers[m.id], events) : marketRow(m, tickers[m.id])));
  const perps = rows.filter((r) => r.market?.kind === "perp");
  const merged = allowsMerged && venue === "all" && perps.length > 0;
  return merged ? [...rows, mergedRow(perps)] : rows;
}

/** Jupiter reports only the Yes price per market; volume and end date come from the event. */
function predictionRow(market: Market, ticker: Ticker | undefined, events: PredictionEvent[]): PickerRow {
  const event = events.find((e) => e.id === market.eventId);
  return {
    key: market.id,
    symbol: market.symbol,
    ref: { symbol: market.symbol, venue: market.venue },
    market,
    event,
    metrics: { last: ticker?.last, volume: event?.volumeUsd, ends: event?.endsAt },
  };
}

function marketRow(market: Market, ticker?: Ticker): PickerRow {
  return {
    key: market.id,
    symbol: market.symbol,
    ref: { symbol: market.symbol, venue: market.venue },
    market,
    metrics: {
      last: ticker?.last,
      change: ticker?.change24h,
      funding: ticker?.fundingLong === undefined ? undefined : funding8h(ticker.fundingLong),
      volume: ticker?.volume24h,
      oi: ticker?.openInterestUsd,
    },
  };
}

// server's spot rule: 4 significant digits, 2..12 decimals
const priceDecimals = (p?: number) => (p && p > 0 ? Math.min(12, Math.max(2, 3 - Math.floor(Math.log10(p)))) : 2);

function hitRow(hit: SpotHit): PickerRow & { market: Market } {
  const market: Market = {
    id: `solana:${hit.mint}`,
    venue: "solana",
    kind: "spot",
    symbol: hit.mint,
    name: `${hit.symbol.toUpperCase()}-SPOT`,
    decimals: priceDecimals(hit.priceUsd),
    tick: 0,
    isolatedOnly: false,
    address: hit.mint,
    pool: hit.pool,
    dex: hit.dex,
    image: hit.image,
  };
  return { key: market.id, symbol: hit.mint, ref: { symbol: hit.mint, venue: "solana" }, market, metrics: { last: hit.priceUsd, volume: hit.volume24hUsd } };
}

/** Merged book: only the totals that add up across venues. */
function mergedRow(perps: PickerRow[]): PickerRow {
  const symbol = perps[0].symbol;
  return {
    key: `merged:${symbol}`,
    symbol,
    ref: { symbol, venue: "merged" },
    metrics: { volume: sumOf(perps, "volume"), oi: sumOf(perps, "oi") },
  };
}

function sumOf(rows: PickerRow[], key: keyof Metrics): number | undefined {
  const values = rows.map((r) => r.metrics[key]).filter((v) => v !== undefined);
  return values.length ? values.reduce((a, b) => a + b, 0) : undefined;
}

function orderRows(groups: PickerRow[][], sort: Sort, searching: boolean): PickerRow[] {
  if (!sort) return (searching ? groups : [...groups].sort(byGroupVolume)).flat();
  if (sort.key === "market") return [...groups].sort(bySymbolName(sort.desc)).flat();
  return groups.flat().sort(byMetric(sort.key, sort.desc));
}

const groupVolume = (rows: PickerRow[]) => sumOf(rows.filter((r) => r.market), "volume") ?? -Infinity;
const byGroupVolume = (a: PickerRow[], b: PickerRow[]) => groupVolume(b) - groupVolume(a);

const bySymbolName = (desc: boolean) => (a: PickerRow[], b: PickerRow[]) => {
  const c = a[0].symbol.localeCompare(b[0].symbol);
  return desc ? -c : c;
};

/** Missing values always last, whichever direction. */
const byMetric = (key: keyof Metrics, desc: boolean) => (a: PickerRow, b: PickerRow) => {
  const x = a.metrics[key];
  const y = b.metrics[key];
  if (x === undefined || y === undefined) return x === y ? 0 : x === undefined ? 1 : -1;
  return desc ? y - x : x - y;
};

/** 24h change in price units, from last and the fractional change. */
export const changeAbs = (last: number, change: number) => last - last / (1 + change);
