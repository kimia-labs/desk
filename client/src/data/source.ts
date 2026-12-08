import type {
  Book,
  CalendarEvent,
  Candle,
  Desk,
  ErrorDto,
  Fill,
  Market,
  NewsItem,
  OrderRequest,
  OrderResult,
  PredictionEvent,
  SecurityMode,
  Side,
  StreamEvent,
  Sub,
  Ticker,
  TpSl,
  Venue,
  VenueAccount,
  WalletStatus,
} from "@/model";

// The UI's only door to data. `mock.ts` and `tauri.ts` implement it; nothing else
// imports either. Every method rejects with ErrorDto.

export type Interval ="1m" | "5m" | "15m" | "1h" | "4h" | "1d";
export type DataSourceKind = "mock" | "rust";
export type DevVenueState = "live" | "frozen" | "error";
export const DEV_ORDER_STATES = [
  "none",
  "unknown",
  "pending",
  "partially_filled",
  "rejected",
  "geo_blocked",
  "not_onboarded",
  "rate_limited",
  "signer",
] as const;
export type DevOrderState = (typeof DEV_ORDER_STATES)[number];

export interface DataSource {
  kind: DataSourceKind;
  // market data
  markets(venue: Venue): Promise<Market[]>;
  tickers(venue: Venue): Promise<Ticker[]>;
  events(): Promise<PredictionEvent[]>;
  book(venue: Venue, symbol: string): Promise<Book>;
  /** from/to: unix seconds */
  candles(venue: Venue, symbol: string, interval: Interval, from: number, to: number): Promise<Candle[]>;
  news(): Promise<NewsItem[]>;
  /** from/to: unix ms; soonest first */
  calendar(from: number, to: number): Promise<CalendarEvent[]>;
  // account
  account(venue: Venue): Promise<VenueAccount>;
  desk(): Promise<Desk>;
  /** own recent fills, newest first; rejects on venues without a history source */
  fills(venue: Venue): Promise<Fill[]>;
  // trading
  placeOrder(venue: Venue, req: OrderRequest): Promise<OrderResult>;
  cancelOrder(venue: Venue, symbol: string, venueOrderId: string): Promise<void>;
  /**
   * Perps: set or replace TP/SL on the open position (side long/short). A missing leg is left
   * as is; remove a leg by cancelling its trigger row in openOrders. Rejects code "unsupported".
   */
  setPositionTpsl(venue: Venue, symbol: string, side: Side, takeProfit?: TpSl | null, stopLoss?: TpSl | null): Promise<void>;
  /** Cancels open orders on one symbol or all; resolves to the count. Rejects code "unsupported". */
  cancelAll(venue: Venue, symbol?: string): Promise<number>;
  /** null = provably dead (safe to re-place); rejects "unknown" = keep checking */
  orderStatus(venue: Venue, clientId: string): Promise<OrderResult | null>;
  // wallet
  walletStatus(): Promise<WalletStatus>;
  walletCreate(): Promise<WalletStatus>;
  walletImport(secret: string): Promise<WalletStatus>;
  walletWatch(pubkey: string): Promise<WalletStatus>;
  /** always prompts in Rust */
  walletExport(): Promise<string>;
  walletDelete(): Promise<WalletStatus>;
  // security
  securityGet(): Promise<SecurityMode>;
  securitySet(mode: SecurityMode): Promise<void>;
  // venue setup
  phoenixRegister(): Promise<void>;
  /** amount: decimal string. Resolves to the tx signature. */
  phoenixFunds(direction: "deposit" | "withdraw", asset: "USDC" | "SOL", amount: string): Promise<string>;
  pacificaBindAgent(): Promise<void>;
  /** Rust code `beta_access_required` → redeem here */
  pacificaClaimAccess(code: string): Promise<void>;
  /** USDC decimal string; main key, always prompts. Never auto-retry on unknown. */
  pacificaWithdraw(amount: string): Promise<void>;
  jupiterClaim(positionPubkey: string): Promise<void>;
  // streams
  /** Replaces any previous stream; first event is `desk`. Returns close. */
  openStream(onEvent: (e: StreamEvent) => void): () => void;
  /** Full desired set every time; the source diffs. */
  setSubs(subs: Sub[]): void;
  /** Mock only: force venue feed states and order outcomes for the Dev tab. */
  dev?: {
    setVenue(venue: Venue, state: DevVenueState): void;
    forceOrder(state: DevOrderState): void;
    forcedOrder(): DevOrderState;
  };
}

/** Active source. Live binding: set once by `initSource` before the app renders data. */
export let source: DataSource;

export async function initSource(kind: DataSourceKind) {
  // lazy: the mock path never loads @tauri-apps/api
  source = kind === "rust" ? (await import("./tauri")).tauriSource : (await import("./mock")).mockSource;
  return source;
}

export function isErrorDto(e: unknown): e is ErrorDto {
  return typeof e === "object" && e !== null && "kind" in e && "message" in e;
}

/** Any rejection → ErrorDto (a non-DTO throw is a bug or transport failure → "other"). */
export function toErrorDto(e: unknown): ErrorDto {
  if (isErrorDto(e)) return e;
  return { kind: "other", message: e instanceof Error ? e.message : String(e) };
}
