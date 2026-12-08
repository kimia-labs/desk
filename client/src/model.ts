// Data shapes. Rust-owned types come from `gen/` (generated from crates/model + src-tauri dto.rs,
// never edit there); only UI-side types live in this file.
import type { VenueId } from "@/gen";

export type {
  Book,
  BookUpdate,
  CalendarEvent,
  CalendarKind,
  Candle,
  CandleUpdate,
  Desk,
  ErrorDto,
  ErrorKind,
  Fill,
  Level,
  Market,
  MarketKind,
  NewsItem,
  OpenOrder,
  OrderKind,
  OrderRequest,
  OrderResult,
  OrderSide,
  OrderStatus,
  Position,
  PredictionEvent,
  PredictionQuote,
  PredictionOutcome,
  SecurityMode,
  Side,
  Size,
  StatusUpdate,
  Trade,
  StreamEvent,
  Sub,
  Ticker,
  TimeInForce,
  TpSl,
  VenueAccount,
  VenueStatus,
  WalletBalances,
  WalletCreated,
  WalletKind,
  WalletStatus,
  WalletStorage,
} from "@/gen";

export type Venue = VenueId;

// ---- UI-side ----

/** What a widget points at. venue "merged" only for Orderbook. */
export type MarketRef = { symbol: string; venue: Venue | "merged" };

export const VENUE_LABEL: Record<Venue, string> = {
  pacifica: "Pacifica",
  phoenix: "Phoenix",
  jupiter_predict: "Jupiter Predict",
};
