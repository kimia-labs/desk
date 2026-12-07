import type { Market, OrderResult, Position, Side } from "@/model";

export const TAKER_FEE = 0.0005;
/** Jupiter Predict fee band is ~2.6–4.7%; estimates use the midpoint. */
export const PREDICT_FEE = 0.035;
export const PREDICT_MIN_USD = 5;
export const LEVERAGES = [1, 2, 3, 5, 10, 20];
export const DEFAULT_SLIPPAGE_BPS = 50;

export function estLiq(entry: number, side: Side, leverage: number) {
  return side === "short" ? entry * (1 + 1 / leverage - 0.005) : entry * (1 - 1 / leverage + 0.005);
}

export function marginFor(notional: number, leverage: number) {
  return notional / leverage;
}

/** Index of the position an order on `side` would reduce (the opposite perp on the same market), or -1. */
export function findReducible(positions: Position[], market: Market, side: Side) {
  const opposite = side === "long" ? "short" : "long";
  return positions.findIndex(
    (p) => p.kind === "perp" && p.venue === market.venue && p.symbol === market.symbol && p.side === opposite,
  );
}

/** Decimal string for the wire (Rust parses exact decimals; never send floats). */
export function decimal(n: number, decimals: number) {
  return String(Number(n.toFixed(decimals)));
}

/** Unknown balance (venue didn't report) never blocks; the venue rejects if short. */
export function insufficient(cost: number, available: number | undefined) {
  return available !== undefined && cost > available;
}

/** Decimals of a step like 0.001 → 3. */
export function stepDecimals(step: number | undefined, fallback: number) {
  if (!step) return fallback;
  const s = String(step);
  return s.includes("e-") ? Number(s.split("e-")[1]) : (s.split(".")[1]?.length ?? 0);
}

export type OrderOutcome = { level: "success" | "info" | "error"; text: string };

/** Toast for a venue OrderResult. `at` = formatted avg price, `requested` = size sent. */
export function orderOutcome(result: OrderResult, describe: string, requested: number, at: string): OrderOutcome {
  switch (result.status) {
    case "filled":
      return { level: "success", text: `Filled ${describe} @ ${at}` };
    case "partially_filled":
      return { level: "info", text: `Filled ${decimal(result.filledSize, 4)} / ${decimal(requested, 4)} · ${describe} @ ${at}. The rest is open.` };
    case "pending":
      return { level: "info", text: `Pending: ${describe}. Waiting for the venue to match it; it can't be cancelled.` };
    case "open":
      return { level: "info", text: `Resting ${describe}` };
    default:
      return { level: "error", text: `Order ${result.status}: ${result.message ?? describe}` };
  }
}
