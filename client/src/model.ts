// Data shapes. Rust-owned types come from `gen/` (generated from crates/model + src-tauri dto.rs,
// never edit there); only UI-side types live in this file.
import type { VenueId } from "@/gen";

export type {
  Book,
  BookUpdate,
  Candle,
  CandleUpdate,
  Desk,
  ErrorDto,
  ErrorKind,
  Level,
  Market,
  MarketKind,
  OpenOrder,
  OrderKind,
  OrderRequest,
  OrderResult,
  OrderSide,
  OrderStatus,
  Position,
  PredictionEvent,
  PredictionOutcome,
  SecurityMode,
  Side,
  Size,
  StatusUpdate,
  StreamEvent,
  Sub,
  Ticker,
  TimeInForce,
  VenueAccount,
  VenueStatus,
  WalletKind,
  WalletStatus,
} from "@/gen";

export type Venue = VenueId;

// ---- UI-side ----

export type NewsItem = {
  id: string;
  source: string;
  title: string;
  url: string;
  coins: string[];
  publishedAt: number;
};

/** What a widget points at. venue "merged" only for Orderbook. */
export type MarketRef = { symbol: string; venue: Venue | "merged" };

export const VENUE_LABEL: Record<Venue, string> = {
  pacifica: "Pacifica",
  phoenix: "Phoenix",
  jupiter_predict: "Jupiter Predict",
};
