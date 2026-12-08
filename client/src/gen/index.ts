// GENERATED from crates/model + client/src-tauri/src/dto.rs. Do not edit.
// Regenerate (from main/): UPDATE_TS=1 cargo test --manifest-path client/src-tauri/Cargo.toml ts_types

export type VenueId = "pacifica" | "phoenix" | "jupiter_predict";

export type VenueStatus = "ok" | "stale" | "disconnected" | "needs_key";

export type MarketKind = "perp" | "prediction" | "spot";

export type Side = "long" | "short" | "yes" | "no";

export type Position = { venue: VenueId, kind: MarketKind, 
/**
 * Canonical coin for perps ("SOL"), market id for predictions.
 */
symbol: string, side: Side, 
/**
 * Perps: base units. Predictions: shares.
 */
size: number, 
/**
 * Perps: USD price. Predictions: price per share 0–1.
 */
entry: number, mark: number, uPnl: number, margin: number, liqPx?: number, equityUsd: number, 
/**
 * Predictions: resolved in the holder's favour and not yet claimed.
 */
claimable?: boolean, 
/**
 * Predictions: on-chain position account (Jupiter Predict position PDA), used for claim / sell.
 */
positionPubkey?: string, 
/**
 * Perps: active take-profit / stop-loss trigger prices on this position.
 */
takeProfit?: number, stopLoss?: number, };

export type OpenOrderType = "limit" | "market" | "stop_market" | "stop_limit" | "take_profit_market" | "take_profit_limit";

export type OpenOrder = { venue: VenueId, symbol: string, side: OrderSide, 
/**
 * Predictions only.
 */
outcome?: Side, 
/**
 * None for market/pending orders.
 */
price?: number, 
/**
 * Remaining size (base units / shares).
 */
size: number, status: OrderStatus, orderType: OpenOrderType, 
/**
 * Trigger orders: the price that fires them.
 */
triggerPrice?: number, venueOrderId: string, clientId?: string, 
/**
 * Unix ms.
 */
createdAt?: number, };

export type Fill = { id: string, venue: VenueId, symbol: string, side: OrderSide, price: number, size: number, feeUsd: number, 
/**
 * Realized PnL when the venue reports it.
 */
pnlUsd?: number, 
/**
 * Unix ms.
 */
at: number, };

export type VenueAccount = { venue: VenueId, status: VenueStatus, equityUsd: number, uPnl: number, positions: Array<Position>, openOrders: Array<OpenOrder>, collateralUsd?: number, availableUsd?: number, marginUsedUsd?: number, };

export type Desk = { totalEquityUsd: number, uPnl: number, venues: Array<VenueAccount>, };

export type Market = { 
/**
 * Unique: "{venue}:{symbol}".
 */
id: string, venue: VenueId, kind: MarketKind, 
/**
 * Canonical coin for perps ("SOL"), market id for predictions.
 */
symbol: string, 
/**
 * Venue display name: "SOL-PERP", or the question for predictions.
 */
name: string, 
/**
 * Decimals shown for prices.
 */
decimals: number, tick: number, 
/**
 * Size step (base units). Absent for predictions.
 */
lot?: number, minSize?: number, maxLeverage?: number, eventId?: string, 
/**
 * Isolated-margin only (Phoenix RWA perps). Desk trades cross margin only: ticket blocks these.
 */
isolatedOnly: boolean, };

export type Ticker = { marketId: string, 
/**
 * Perps: USD. Predictions: Yes price 0–1.
 */
last: number, 
/**
 * Fraction: 0.0076 = +0.76%.
 */
change24h: number, 
/**
 * None until known. Pacifica/Phoenix: from cached 1h candles; Jupiter: never.
 */
high24h?: number, low24h?: number, 
/**
 * None when the venue doesn't provide it (Jupiter Predict).
 */
volume24h?: number, 
/**
 * Perps only.
 */
openInterestUsd?: number, 
/**
 * Hourly funding as a fraction, perps only. Positive = longs pay shorts.
 */
fundingLong?: number, fundingShort?: number, 
/**
 * Unix ms.
 */
updatedAt: number, };

export type Level = { price: number, size: number, venue: VenueId, };

export type Book = { 
/**
 * Best first.
 */
bids: Array<Level>, 
/**
 * Best first.
 */
asks: Array<Level>, 
/**
 * Unix ms.
 */
updatedAt: number, };

export type Candle = { 
/**
 * Unix seconds, bar open.
 */
time: number, open: number, high: number, low: number, close: number, volume: number, };

export type Trade = { price: number, 
/**
 * Base units.
 */
size: number, 
/**
 * Taker side.
 */
side: OrderSide, 
/**
 * Unix ms.
 */
time: number, 
/**
 * Venue flagged it a liquidation (Pacifica only; others always false).
 */
liquidation: boolean, };

export type PredictionOutcome = { marketId: string, label: string, };

export type PredictionEvent = { id: string, title: string, category: string, 
/**
 * Unix ms.
 */
endsAt: number, volumeUsd: number, source: string, outcomes: Array<PredictionOutcome>, };

export type NewsItem = { id: string, source: string, title: string, url: string, coins: Array<string>, 
/**
 * Unix ms.
 */
publishedAt: number, };

export type CalendarKind = "earnings" | "market_hours" | "resolution";

export type CalendarEvent = { id: string, kind: CalendarKind, title: string, symbols: Array<string>, 
/**
 * Unix ms. Date-only events (earnings, hours) = 00:00 UTC of that day.
 */
at: number, source: string, };

export type OrderSide = "buy" | "sell";

export type TimeInForce = "gtc" | "ioc" | "post_only";

export type OrderKind = { "type": "market", slippageBps?: number | null, } | { "type": "limit", price: string, tif: TimeInForce, };

export type Size = { "unit": "base", "value": string } | { "unit": "usd", "value": string };

export type TpSl = { triggerPrice: string, 
/**
 * Limit price once triggered; None = market (venue slippage default).
 */
limitPrice?: string | null, };

export type OrderRequest = { 
/**
 * Set by the app, unique per order. Used to reconcile after `Error::Unknown`.
 */
clientId: string, 
/**
 * Canonical symbol (perps) or market id (predictions).
 */
symbol: string, side: OrderSide, 
/**
 * Predictions only: Side::Yes / Side::No.
 */
outcome?: Side | null, kind: OrderKind, size: Size, reduceOnly: boolean, 
/**
 * Perps only; venue default when None.
 */
leverage?: number | null, 
/**
 * Perps only. Attached to the position this order opens. Fires on last trade price
 * (Pacifica default) or mark price (Phoenix).
 */
takeProfit?: TpSl | null, stopLoss?: TpSl | null, };

export type OrderStatus = "filled" | "partially_filled" | "open" | "pending" | "cancelled" | "rejected";

export type OrderResult = { clientId: string, venueOrderId: string | null, status: OrderStatus, filledSize: number, avgPrice: number | null, 
/**
 * On-chain venues.
 */
txSignature: string | null, 
/**
 * Rejection / info text for the toast.
 */
message: string | null, };

export type ErrorKind = "network" | "timeout" | "http" | "rate_limited" | "rejected" | "geo_blocked" | "not_onboarded" | "auth" | "signer" | "decode" | "unknown" | "other";

export type ErrorDto = { kind: ErrorKind, message: string, 
/**
 * Venue code (`Rejected`) or HTTP status (`Http`).
 */
code?: string, retryAfterMs?: number, };

export type WalletKind = "none" | "key" | "watch_only";

export type WalletStatus = { kind: WalletKind, pubkey?: string, 
/**
 * Pacifica agent key bound to the main wallet (trades sign with it).
 */
pacificaAgent?: string, };

export type SecurityMode = { "mode": "every_trade" } | { "mode": "window", minutes: number, };

export type Merged = "merged";

export type BookVenue = VenueId | Merged;

export type Sub = { "type": "ticker", venue: VenueId, symbol: string, } | { "type": "book", venue: BookVenue, symbol: string, depth?: number, venues?: Array<VenueId>, } | { "type": "candles", venue: VenueId, symbol: string, interval: string, } | { "type": "trades", venue: VenueId, symbol: string, };

export type StreamEvent = { "type": "ticker", "data": Ticker } | { "type": "book", "data": BookUpdate } | { "type": "candle", "data": CandleUpdate } | { "type": "trades", "data": TradesUpdate } | { "type": "account", "data": VenueAccount } | { "type": "status", "data": StatusUpdate } | { "type": "desk", "data": Desk };

export type BookUpdate = { marketId: string, book: Book, };

export type CandleUpdate = { marketId: string, interval: string, candle: Candle, };

export type TradesUpdate = { marketId: string, trades: Array<Trade>, };

export type StatusUpdate = { venue: VenueId, status: VenueStatus, };
