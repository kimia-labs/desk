import type { Market, OrderRequest, Position, TpSl } from "@/model";
import type { TpslLeg as PositionLeg } from "@/lib/tradeActions";
import {
  DEFAULT_SLIPPAGE_BPS,
  TAKER_FEE,
  decimal,
  insufficient,
  leverageError,
  marginFor,
  priceError,
  sizeError,
  stepDecimals,
  validateTpsl,
  wireTpsl,
  type PerpSide,
  type TpslLeg,
} from "@/lib/trading";
import { tpslError } from "@/widgets/positions/positionMath";

// Pure builders for the Complex orders widget: Bracket (entry + TP + SL as one OrderRequest)
// and OCO exit (TP + SL on an open position; venue-native, one fills and the other dies with it).

export type EntryType = "market" | "limit";

export type BracketDraft = {
  side: PerpSide;
  entryType: EntryType;
  limitPrice: string;
  size: string;
  leverage: number;
  takeProfit: string;
  stopLoss: string;
};

export const DEFAULT_LEVERAGE = 5;
export const EMPTY_BRACKET: BracketDraft = {
  side: "long",
  entryType: "market",
  limitPrice: "",
  size: "",
  leverage: DEFAULT_LEVERAGE,
  takeProfit: "",
  stopLoss: "",
};

const DEFAULT_LOT = 0.01;
const SIZE_DECIMALS_WITHOUT_LOT = 6;

type Sizing = Pick<Market, "symbol" | "tick" | "lot" | "decimals" | "minSize" | "maxLeverage">;

export type BracketContext = {
  market: Sizing;
  /** taker-side top of book (or last) used for market entries */
  marketPrice: number;
  availableUsd?: number;
};

export type BracketQuote = { entry: number; size: number; notional: number; margin: number; fee: number };

const parsed = (text: string) => Number(text) || 0;
const leg = (text: string): TpslLeg | undefined => (text.trim() === "" ? undefined : { trigger: Number(text) });
const priceDecimals = (m: Sizing) => stepDecimals(m.tick, m.decimals);

export function bracketQuote(draft: BracketDraft, ctx: BracketContext): BracketQuote {
  const entry = draft.entryType === "limit" ? parsed(draft.limitPrice) : ctx.marketPrice;
  const size = parsed(draft.size);
  const notional = size * entry;
  return { entry, size, notional, margin: marginFor(notional, draft.leverage), fee: notional * TAKER_FEE };
}

export function bracketLegs(draft: Pick<BracketDraft, "takeProfit" | "stopLoss">) {
  return { takeProfit: leg(draft.takeProfit), stopLoss: leg(draft.stopLoss) };
}

/** First reason the bracket can't be sent, else null. */
export function bracketError(draft: BracketDraft, ctx: BracketContext): string | null {
  const q = bracketQuote(draft, ctx);
  const minOrder = Math.max(ctx.market.lot ?? DEFAULT_LOT, ctx.market.minSize ?? 0);
  if (draft.entryType === "limit" && !(q.entry > 0)) return "Enter a limit price";
  const limitProblem = draft.entryType === "limit" ? priceError(q.entry, ctx.market.tick, "Limit price") : null;
  if (limitProblem) return limitProblem;
  if (!(q.entry > 0)) return "Waiting for a price";
  if (!(q.size > 0)) return "Enter a size";
  const sizeProblem = sizeError(q.size, { minOrder, lot: ctx.market.lot, symbol: ctx.market.symbol }) ?? leverageError(draft.leverage, ctx.market.maxLeverage);
  if (sizeProblem) return sizeProblem;
  const legs = bracketLegs(draft);
  if (!legs.takeProfit) return "Enter a take profit";
  if (!legs.stopLoss) return "Enter a stop loss";
  const errors = validateTpsl({ entry: q.entry, side: draft.side, ...legs });
  const tpslProblem = errors.takeProfit ?? errors.stopLoss;
  if (tpslProblem) return tpslProblem;
  if (insufficient(q.margin + q.fee, ctx.availableUsd)) return "Insufficient margin";
  return null;
}

/** One order: entry with TP and SL attached (both trigger at market). */
export function buildBracket(draft: BracketDraft, ctx: BracketContext, clientId: string): OrderRequest {
  const decimals = priceDecimals(ctx.market);
  const legs = bracketLegs(draft);
  const kind: OrderRequest["kind"] =
    draft.entryType === "limit"
      ? { type: "limit", price: decimal(parsed(draft.limitPrice), decimals), tif: "gtc" }
      : { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS };
  return {
    clientId,
    symbol: ctx.market.symbol,
    side: draft.side === "long" ? "buy" : "sell",
    kind,
    size: { unit: "base", value: decimal(parsed(draft.size), stepDecimals(ctx.market.lot, SIZE_DECIMALS_WITHOUT_LOT)) },
    reduceOnly: false,
    leverage: draft.leverage,
    takeProfit: wireTpsl(legs.takeProfit, decimals),
    stopLoss: wireTpsl(legs.stopLoss, decimals),
  };
}

// ---- OCO exit ----

export type ExitDraft = Record<PositionLeg, string>;
export const EMPTY_EXIT: ExitDraft = { takeProfit: "", stopLoss: "" };
export type ExitErrors = Partial<Record<PositionLeg, string>>;
const EXIT_LEGS: PositionLeg[] = ["takeProfit", "stopLoss"];

/** Both legs required; each must sit on the right side of the live mark. */
export function exitErrors(position: Position, draft: ExitDraft): ExitErrors {
  const errors: ExitErrors = {};
  for (const name of EXIT_LEGS) {
    const error = draft[name].trim() === "" ? "Required" : tpslError(name, Number(draft[name]), position.mark, position.side);
    if (error) errors[name] = error;
  }
  return errors;
}

/** Wire legs rounded to the tick; market once triggered. */
export function exitLegs(draft: ExitDraft, decimals: number): Record<PositionLeg, TpSl> {
  const wire = (text: string): TpSl => ({ triggerPrice: decimal(Number(text), decimals), limitPrice: null });
  return { takeProfit: wire(draft.takeProfit), stopLoss: wire(draft.stopLoss) };
}
