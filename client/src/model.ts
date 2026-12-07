// Normalized model (Rust → UI). Single source of truth for data shapes; edit here only.
// Account types follow vault Integrations.md "Normalized model" exactly, plus optional
// collateral/available/marginUsed (needed by Balances + sidebar popover).
// Market/book/candle/news/event types are UI-side; copy back into Integrations.md when settled.

export type Venue = "pacifica" | "phoenix" | "jupiter_predict";
export type VenueStatus = "ok" | "stale" | "disconnected" | "needs_key";
export type MarketKind = "perp" | "prediction" | "spot";

/** perps: long | short · predictions: the outcome held, yes | no */
export type Side = "long" | "short" | "yes" | "no";

export type Position = {
  venue: Venue;
  kind: MarketKind;
  /** canonical coin for perps ("SOL"), market id for predictions */
  symbol: string;
  side: Side;
  /** perps: base units · predictions: shares */
  size: number;
  /** perps: USD price · predictions: price per share 0–1 */
  entry: number;
  mark: number;
  uPnl: number;
  margin: number;
  liqPx?: number;
  equityUsd: number;
  /** Jupiter Predict: resolved win not yet claimed → Claim button */
  claimable?: boolean;
};

/** Mirrors crates/model (Rust). Jupiter Predict pending orders arrive as status "pending" (not cancellable). */
export type OpenOrder = {
  venue: Venue;
  symbol: string;
  side: "buy" | "sell";
  /** predictions only */
  outcome?: "yes" | "no";
  /** absent for market / pending */
  price?: number;
  /** remaining, base units or shares */
  size: number;
  status: "filled" | "partially_filled" | "open" | "pending" | "cancelled" | "rejected";
  venueOrderId: string;
  clientId?: string;
  /** unix ms */
  createdAt?: number;
};

export type VenueAccount = {
  venue: Venue;
  status: VenueStatus;
  equityUsd: number;
  uPnl: number;
  positions: Position[];
  /** always present, may be empty */
  openOrders: OpenOrder[];
  collateralUsd?: number;
  availableUsd?: number;
  marginUsedUsd?: number;
};

export type Desk = { totalEquityUsd: number; uPnl: number; venues: VenueAccount[] };

// ---- UI-side market data ----

export type Market = {
  /** unique: `${venue}:${symbol}` */
  id: string;
  venue: Venue;
  kind: MarketKind;
  /** canonical coin for perps ("SOL"), market id for predictions ("sol-300-mar") */
  symbol: string;
  /** venue display name: "SOL-PERP", or the question for predictions */
  name: string;
  /** decimals shown for prices (perps); predictions are shown in ¢ */
  decimals: number;
  tick: number;
  eventId?: string;
};

export type Ticker = {
  marketId: string;
  /** perps: USD · predictions: Yes price 0–1 */
  last: number;
  /** fraction, 0.0076 = +0.76% */
  change24h: number;
  /** optional: Pacifica/Phoenix don't provide them → render "—" */
  high24h?: number;
  low24h?: number;
  volume24h: number;
  /** perps only */
  openInterestUsd?: number;
  /** hourly funding as fraction, perps only */
  fundingLong?: number;
  fundingShort?: number;
  updatedAt: number;
};

export type Level = { price: number; size: number; venue: Venue };
export type Book = { bids: Level[]; asks: Level[]; updatedAt: number };

/** time = unix seconds */
export type Candle = { time: number; open: number; high: number; low: number; close: number; volume: number };

export type NewsItem = {
  id: string;
  source: string;
  title: string;
  url: string;
  coins: string[];
  publishedAt: number;
};

export type PredictionOutcome = { marketId: string; label: string };

export type PredictionEvent = {
  id: string;
  title: string;
  category: string;
  endsAt: number;
  volumeUsd: number;
  source: string;
  outcomes: PredictionOutcome[];
};

/** What a widget points at. venue "merged" only for Orderbook. */
export type MarketRef = { symbol: string; venue: Venue | "merged" };

export const VENUE_LABEL: Record<Venue, string> = {
  pacifica: "Pacifica",
  phoenix: "Phoenix",
  jupiter_predict: "Jupiter Predict",
};
