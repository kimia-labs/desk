import { sizeText } from "@/lib/bestVenue";
import { VENUE_LABEL, type Market, type OrderRequest, type Position, type TpSl } from "@/model";
import type { TpslLeg as PositionLeg } from "@/lib/tradeActions";
import {
  TAKER_FEE,
  decimal,
  exitWarning,
  insufficient,
  leverageError,
  marginFor,
  minOrderSize,
  minOrderText,
  priceError,
  priceWarning,
  sizeError,
  stepDecimals,
  validateTpsl,
  wireTpsl,
  type PerpSide,
  type TpslLeg,
} from "@/lib/trading";
import { marketSlippageBps } from "@/store/settings";
import { isSameCoin } from "@/widgets/order-ticket/carryOver";
import type { TicketLeverage } from "@/widgets/order-ticket/leverage";
import { tpslError } from "@/widgets/positions/positionMath";

// Pure builders for the Complex orders widget: Bracket (entry + TP + SL as one OrderRequest)
// and OCO exit (TP + SL on an open position; venue-native, one fills and the other dies with it).

export type EntryType = "market" | "limit";

export type BracketDraft = {
  side: PerpSide;
  entryType: EntryType;
  limitPrice: string;
  size: string;
  takeProfit: string;
  stopLoss: string;
};

export const EMPTY_BRACKET: BracketDraft = {
  side: "long",
  entryType: "market",
  limitPrice: "",
  size: "",
  takeProfit: "",
  stopLoss: "",
};

export type BracketContext = {
  market: Market;
  /** taker-side top of book (or last) used for market entries */
  marketPrice: number;
  availableUsd?: number;
  leverage: TicketLeverage;
};

export type BracketQuote = { entry: number; size: number; notional: number; margin: number; fee: number };

const parsed = (text: string) => Number(text) || 0;
const leg = (text: string): TpslLeg | undefined => (text.trim() === "" ? undefined : { trigger: Number(text) });
export const priceDecimals = (m: Market) => stepDecimals(m.tick, m.decimals);

export function bracketQuote(draft: BracketDraft, ctx: BracketContext): BracketQuote {
  const entry = draft.entryType === "limit" ? parsed(draft.limitPrice) : ctx.marketPrice;
  const size = parsed(draft.size);
  const notional = size * entry;
  return { entry, size, notional, margin: marginFor(notional, ctx.leverage.value), fee: notional * TAKER_FEE };
}

export function bracketLegs(draft: Pick<BracketDraft, "takeProfit" | "stopLoss">) {
  return { takeProfit: leg(draft.takeProfit), stopLoss: leg(draft.stopLoss) };
}

/** First reason the bracket can't be sent, else null. */
export function bracketError(draft: BracketDraft, ctx: BracketContext): string | null {
  const q = bracketQuote(draft, ctx);
  if (draft.entryType === "limit" && !(q.entry > 0)) return "Enter a limit price";
  const limitProblem = draft.entryType === "limit" ? priceError(q.entry, ctx.market.tick, "Limit price") : null;
  if (limitProblem) return limitProblem;
  if (!(q.entry > 0)) return "Waiting for a price";
  if (!(q.size > 0)) return "Enter a size";
  const minOrder = minOrderSize(ctx.market, q.entry);
  if (q.size < minOrder) return minOrderText(minOrder, ctx.market.symbol, q.entry);
  const sizeProblem = sizeError(q.size, { minOrder, lot: ctx.market.lot, symbol: ctx.market.symbol }) ?? (ctx.leverage.toSend === undefined ? null : leverageError(ctx.leverage.toSend, ctx.market.maxLeverage));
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
      : { type: "market", slippageBps: marketSlippageBps() };
  return {
    clientId,
    symbol: ctx.market.symbol,
    side: draft.side === "long" ? "buy" : "sell",
    kind,
    size: { unit: "base", value: sizeText(parsed(draft.size), ctx.market) },
    reduceOnly: false,
    leverage: ctx.leverage.toSend,
    takeProfit: wireTpsl(legs.takeProfit, decimals),
    stopLoss: wireTpsl(legs.stopLoss, decimals),
  };
}

/** "Bracket Long 1.5 SOL" */
export const bracketLabel = (draft: BracketDraft, market: Market) => {
  const size = parsed(draft.size);
  return `Bracket ${draft.side === "long" ? "Long" : "Short"}${size > 0 ? ` ${sizeText(size, market)}` : ""} ${market.symbol}`;
};

/** Review and approval text, read from the order that is sent. */
export function describeBracket(draft: BracketDraft, ctx: BracketContext): string {
  const { kind, takeProfit, stopLoss } = buildBracket(draft, ctx, "");
  const at = kind.type === "limit" ? ` @ ${kind.price}` : "";
  const exits = [takeProfit && `TP ${takeProfit.triggerPrice}`, stopLoss && `SL ${stopLoss.triggerPrice}`].filter(Boolean).join(", ");
  return `${bracketLabel(draft, ctx.market)}${at} on ${VENUE_LABEL[ctx.market.venue]}${exits && ` · ${exits}`}`;
}

/** Why the limit price or an exit needs an explicit confirm, or null. `liq`: est. liquidation price after the entry. */
export function bracketPriceNote(draft: BracketDraft, ctx: BracketContext, liq?: number | null): string | null {
  const { side } = draft;
  const limit = draft.entryType === "limit" && priceWarning({ side: side === "long" ? "buy" : "sell", price: parsed(draft.limitPrice), market: ctx.marketPrice });
  const exits = exitWarning({ side, price: bracketQuote(draft, ctx).entry, liqs: [liq], ...bracketLegs(draft) });
  return [limit, exits].filter(Boolean).join(". ") || null;
}

/** What stays typed on another market, as in the ticket: the size and exits only for the same coin, never the limit price. */
export const carryBracket = (from: Market, to: Market, draft: BracketDraft): BracketDraft => ({
  ...draft,
  limitPrice: "",
  ...(isSameCoin(from, to) ? {} : { size: "", takeProfit: "", stopLoss: "" }),
});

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

/** Why the typed exits need an explicit confirm, or null. */
export const exitNote = (position: Position, draft: ExitDraft, liq: number | null | undefined) =>
  exitWarning({ side: position.side, price: position.mark, than: "mark", liqs: [liq], takeProfit: leg(draft.takeProfit), stopLoss: leg(draft.stopLoss) });
