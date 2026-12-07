import type { Market, Side } from "@/model";
import type { OpenPosition, useAccount } from "@/store/account";

export const TAKER_FEE = 0.0005;
/** Jupiter Predict fee band is ~2.6–4.7%; mock uses the midpoint. */
export const PREDICT_FEE = 0.035;
export const PREDICT_MIN_USD = 5;
export const LEVERAGES = [1, 2, 3, 5, 10, 20];

export function estLiq(entry: number, side: Side, leverage: number) {
  return side === "short" ? entry * (1 + 1 / leverage - 0.005) : entry * (1 - 1 / leverage + 0.005);
}

export function marginFor(notional: number, leverage: number) {
  return notional / leverage;
}

export type OrderRequest = {
  market: Market;
  side: Side;
  type: "market" | "limit";
  /** perps: est. entry or limit price · predictions: price per share */
  price: number;
  /** perps: base units · predictions: shares */
  size: number;
  leverage: number;
  reduceOnly: boolean;
};

export type OrderResult = { status: "filled" | "resting"; price: number } | { status: "failed"; reason: string };

const FAIL_REASONS = ["Slippage exceeded", "Venue rejected order", "Blockhash expired, try again"];
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Mock venue submit: 600–1200ms latency, ~10% failure, market orders fill into the account store. */
export async function submitOrder(order: OrderRequest): Promise<OrderResult> {
  await sleep(600 + Math.random() * 600);
  if (Math.random() < 0.1) return { status: "failed", reason: FAIL_REASONS[Math.floor(Math.random() * FAIL_REASONS.length)] };
  if (order.type === "limit") return { status: "resting", price: order.price };
  // dynamic import keeps the pure math above importable in bun test (store needs `window`)
  const account = (await import("@/store/account")).useAccount.getState();
  if (order.reduceOnly) reduce(order, account);
  else open(order, account);
  return { status: "filled", price: order.price };
}

type Account = ReturnType<typeof useAccount.getState>;

function open({ market, side, price, size, leverage }: OrderRequest, account: Account) {
  const notional = price * size;
  const fill: OpenPosition = {
    venue: market.venue,
    kind: market.kind,
    symbol: market.symbol,
    side,
    size,
    entry: price,
    margin: market.kind === "prediction" ? 0 : marginFor(notional, leverage),
    liqPx: market.kind === "prediction" ? undefined : estLiq(price, side, leverage),
  };
  const cost = market.kind === "prediction" ? notional * (1 + PREDICT_FEE) : fill.margin + notional * TAKER_FEE;
  account.addFill(fill, cost);
}

/** Reduce-only: shrink the opposite position; the store has no partial close, so close then re-open the rest. */
function reduce({ market, side, price, size }: OrderRequest, { positions, closePosition, addFill }: Account) {
  const index = findReducible(positions, market, side);
  if (index < 0) return;
  const p = positions[index];
  const closed = Math.min(size, p.size);
  const direction = p.side === "short" ? -1 : 1;
  const realized = (price - p.entry) * closed * direction - price * closed * TAKER_FEE;
  const rest = p.size - closed;
  closePosition(index, realized);
  if (rest <= 0) return;
  const margin = (p.margin * rest) / p.size;
  addFill({ ...p, size: rest, margin }, margin);
}

/** Index of the position an order on `side` would reduce (the opposite perp on the same market), or -1. */
export function findReducible(positions: OpenPosition[], market: Market, side: Side) {
  const opposite = side === "long" ? "short" : "long";
  return positions.findIndex(
    (p) => p.kind === "perp" && p.venue === market.venue && p.symbol === market.symbol && p.side === opposite,
  );
}
