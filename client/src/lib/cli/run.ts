import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { cancelAllOrders, closePosition, isCancellable, plural } from "@/lib/tradeActions";
import { DEFAULT_SLIPPAGE_BPS, decimal, needsReview, orderOutcome, stepDecimals, type OrderOutcome, type Rung } from "@/lib/trading";
import { VENUE_LABEL, type ErrorDto, type Market, type MarketRef, type OrderRequest, type OrderResult } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { useCli } from "@/store/cli";
import { findMarket, useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import {
  DEFAULT_DRAFT,
  TYPE_INFO,
  algoKind,
  draftError,
  ladderAverage,
  ladderFor,
  rungError,
  summarizeBatch,
  type AdvancedDraft,
  type Route,
  type TicketType,
} from "@/widgets/order-ticket/orderTypes";
import { CliError, HELP_TEXT, parse, type CliCommand, type CliSide } from "./parser";
import { expand } from "./resolve";

// Runs a CLI line through the Order ticket's paths: same validation (draftError, rungError), review
// rule (needsReview), Touch ID, placeOrder / placeOrders / algoStart, and tradeActions for close /
// cancel. One CLI trade at a time; an unconfirmed order locks CLI trading until checked, never re-sent.

export type CliOutput = { ok: boolean; text: string };
export type CliContext = {
  /** The CLI's linked market, or the focused widget's for key binds. */
  market: MarketRef | undefined;
  /** Review prompt for orders needsReview flags; resolves true to send. */
  confirm: (prompt: string) => Promise<boolean>;
};

type TradeCommand = Extract<CliCommand, { type: "order" | "scale" | "chase" | "twap" }>;
type Plan = { type: TicketType; side: CliSide; size: number; price: number; limitPrice?: number; draft: AdvancedDraft; rungs: Rung[]; describe: string };

/** CLI orders carry no leverage (venue default), so review assumes 1x: margin = notional. */
const REVIEW_LEVERAGE = 1;
const DEFAULT_LOT = 0.01;
const SIZE_DECIMALS_WITHOUT_LOT = 6;
const LABEL_DECIMALS = 4;

let inFlight = false;
/** describe of an order the venue never confirmed; CLI trading waits until the user checks it */
let unconfirmed: string | null = null;

const ok = (text: string): CliOutput => ({ ok: true, text });
const fail = (text: string): CliOutput => ({ ok: false, text });

export async function runCli(line: string, ctx: CliContext): Promise<CliOutput> {
  const { variables, aliases } = useCli.getState();
  const expanded = expand(line, { variables, aliases });
  if (!expanded.ok) return fail(expanded.error);
  const parsed = parse(expanded.value);
  if (!parsed.ok) return fail(parsed.error);
  try {
    return await execute(parsed.value, ctx);
  } catch (e) {
    if (e instanceof CliError) return fail(e.message);
    throw e;
  }
}

async function execute(cmd: CliCommand, ctx: CliContext): Promise<CliOutput> {
  switch (cmd.type) {
    case "help":
      return ok(HELP_TEXT);
    case "set":
      useCli.getState().setVariable(cmd.name, cmd.value);
      return ok(`@${cmd.name} = ${cmd.value}`);
    case "alias":
      useCli.getState().setAlias(cmd.name, cmd.body);
      return ok(`${cmd.name} → ${cmd.body}`);
    case "cancel":
      return cancel(cmd.scope === "all" ? undefined : (cmd.symbol ?? requireMarket(ctx.market).symbol));
    case "close":
      return exclusive(() => close(cmd.fraction, ctx.market));
    default:
      return exclusive(() => trade(cmd, ctx));
  }
}

async function exclusive(run: () => Promise<CliOutput>): Promise<CliOutput> {
  if (inFlight) throw new CliError("An order is still in flight");
  if (unconfirmed) throw new CliError(`${unconfirmed} isn't confirmed yet. Check it from its notification first.`);
  inFlight = true;
  try {
    return await run();
  } finally {
    inFlight = false;
  }
}

// ---- guards ----

function requireSigner() {
  if (!canTrade(useAccount.getState().wallet)) throw new CliError("Connect a wallet that can sign to trade");
}

function requireMarket(ref: MarketRef | undefined): MarketRef {
  if (!ref) throw new CliError("No market: link the CLI or focus a widget with a market");
  return ref;
}

/** Same blocks as the ticket's blockReason, for the market-level checks. */
function perpMarket(ref: MarketRef | undefined): Market {
  requireSigner();
  const { symbol, venue } = requireMarket(ref);
  if (venue === "merged") throw new CliError("Pick a single-venue market");
  const market = findMarket({ symbol, venue });
  if (!market) throw new CliError(`Market ${symbol} not found`);
  if (market.kind === "prediction") throw new CliError("Perps only");
  if (market.isolatedOnly) throw new CliError("Isolated-margin market, not supported yet");
  if (useMarket.getState().feeds[market.venue].status !== "live") throw new CliError(`${VENUE_LABEL[market.venue]} not connected`);
  if (useUi.getState().venueGates[market.venue] === "geo_blocked") throw new CliError("Not available in your region");
  return market;
}

// ---- close / cancel (tradeActions authorize and report through toasts) ----

async function close(fraction: number, ref: MarketRef | undefined): Promise<CliOutput> {
  const market = perpMarket(ref);
  const positions = useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [];
  const position = positions.find((p) => p.venue === market.venue && p.symbol === market.symbol);
  if (!position) throw new CliError(`No open ${market.name} position on ${VENUE_LABEL[market.venue]}`);
  await closePosition(position, fraction);
  return ok(`Close ${Math.round(fraction * 100)}% ${market.name} ${position.side}: sent, result in notifications`);
}

/** symbol undefined = every market. */
async function cancel(symbol: string | undefined): Promise<CliOutput> {
  requireSigner();
  const orders = useAccount.getState().desk?.venues.flatMap((v) => v.openOrders) ?? [];
  const targets = orders.filter(isCancellable).filter((o) => symbol === undefined || o.symbol === symbol);
  if (targets.length === 0) return fail(symbol ? `No open ${symbol} orders` : "Nothing to cancel");
  const count = await cancelAllOrders([...new Set(targets.map((o) => o.venue))], symbol);
  return ok(`Cancelled ${plural(count, "order")}`);
}

// ---- orders ----

async function trade(cmd: TradeCommand, ctx: CliContext): Promise<CliOutput> {
  const market = perpMarket(ctx.market);
  const plan = planTrade(cmd, market);
  const available = useAccount.getState().desk?.venues.find((v) => v.venue === market.venue)?.availableUsd;
  const review = needsReview({ kind: "perp", notional: plan.size * plan.price, leverage: REVIEW_LEVERAGE, reduceOnly: false }, available, useSettings.getState());
  if (review.review && !(await ctx.confirm(reviewPrompt(plan.describe, review.pct)))) return fail("Cancelled");
  if (!(await authorize(plan.describe))) return fail("Touch ID cancelled");
  try {
    return await SEND[TYPE_INFO[plan.type].route](plan, market);
  } catch (e) {
    if (e instanceof CliError) throw e;
    throw new CliError(errorText(toErrorDto(e), market));
  }
}

const reviewPrompt = (describe: string, pct: number | undefined) =>
  pct === undefined ? `Review: ${describe}` : `Large order: ${Math.round(pct)}% of available. ${describe}`;

function ticketType(cmd: TradeCommand): TicketType {
  if (cmd.type === "order") return cmd.price === undefined ? "market" : "limit";
  return cmd.type;
}

function draftFor(cmd: TradeCommand): AdvancedDraft {
  if (cmd.type === "scale") return { ...DEFAULT_DRAFT, lots: String(cmd.count), priceA: String(cmd.from), priceB: String(cmd.to) };
  if (cmd.type === "twap") return { ...DEFAULT_DRAFT, minutes: String(cmd.minutes) };
  return DEFAULT_DRAFT;
}

/** Ticket's reference price: limit price, ladder midpoint, else the taker side of the book or last. */
function referencePrice(cmd: TradeCommand, market: Market): number {
  if (cmd.type === "order" && cmd.price !== undefined) return cmd.price;
  if (cmd.type === "scale") return (cmd.from + cmd.to) / 2;
  const { books, tickers } = useMarket.getState();
  const book = books[market.id];
  const top = cmd.side === "buy" ? book?.asks[0]?.price : book?.bids[0]?.price;
  const price = top ?? tickers[market.id]?.last ?? 0;
  if (!(price > 0)) throw new CliError(`Waiting for a ${market.name} price`);
  return price;
}

function planTrade(cmd: TradeCommand, market: Market): Plan {
  const type = ticketType(cmd);
  const draft = draftFor(cmd);
  const reference = referencePrice(cmd, market);
  const size = cmd.size.unit === "base" ? cmd.size.value : cmd.size.value / reference;
  const lot = market.lot ?? DEFAULT_LOT;
  const minOrder = Math.max(lot, market.minSize ?? 0);
  if (size < minOrder) throw new CliError(`Size ${decimal(size, LABEL_DECIMALS)} ${market.symbol} is below the minimum ${minOrder}`);
  const last = useMarket.getState().tickers[market.id]?.last ?? 0;
  const typeError = draftError(type, draft, { venue: market.venue, size, minOrder, side: cmd.side, last });
  if (typeError) throw new CliError(typeError);
  const rungs = ladderFor(type, draft, { side: cmd.side, size, quote: last, tick: market.tick, lot, minOrder, venue: market.venue });
  const ladderProblem = rungError(rungs, minOrder) ?? (type === "scale" && rungs.length === 0 ? "Ladder isn't ready" : null);
  if (ladderProblem) throw new CliError(ladderProblem);
  const limitPrice = cmd.type === "order" ? cmd.price : undefined;
  return { type, side: cmd.side, size, price: ladderAverage(rungs) || reference, limitPrice, draft, rungs, describe: describe(type, cmd.side, size, market, limitPrice) };
}

/** "TWAP Long 1.5 SOL on Phoenix", "Long 1 SOL @ 150.00 on Pacifica" (ticket wording). */
function describe(type: TicketType, side: CliSide, size: number, market: Market, limitPrice?: number) {
  const verb = TYPE_INFO[type].route === "single" ? "" : `${TYPE_INFO[type].name} `;
  const at = limitPrice === undefined ? "" : ` @ ${formatNumber(limitPrice, market.decimals)}`;
  return `${verb}${side === "buy" ? "Long" : "Short"} ${decimal(size, LABEL_DECIMALS)} ${market.symbol}${at} on ${VENUE_LABEL[market.venue]}`;
}

const sizeWire = (size: number, market: Market) => decimal(size, stepDecimals(market.lot, SIZE_DECIMALS_WITHOUT_LOT));
const priceWire = (price: number, market: Market) => decimal(price, stepDecimals(market.tick, market.decimals));

function request(plan: Plan, market: Market, kind: OrderRequest["kind"], size: number): OrderRequest {
  return { clientId: crypto.randomUUID(), symbol: market.symbol, side: plan.side, kind, size: { unit: "base", value: sizeWire(size, market) }, reduceOnly: false };
}

const SEND: Record<Route, (plan: Plan, market: Market) => Promise<CliOutput>> = {
  single: sendSingle,
  batch: sendScale,
  algo: sendAlgo,
};

async function sendSingle(plan: Plan, market: Market): Promise<CliOutput> {
  const kind: OrderRequest["kind"] =
    plan.limitPrice === undefined ? { type: "market", slippageBps: DEFAULT_SLIPPAGE_BPS } : { type: "limit", price: priceWire(plan.limitPrice, market), tif: "gtc" };
  const order = request(plan, market, kind, plan.size);
  try {
    const o = outcome(await source.placeOrder(market.venue, order), plan, market);
    return { ok: o.level !== "error", text: o.text };
  } catch (e) {
    if (toErrorDto(e).kind === "unknown") holdUntilChecked(plan, market, order.clientId);
    throw e;
  }
}

/** Every rung in one placeOrders call; unconfirmed rungs are checked once, never re-sent (ticket's sendScale). */
async function sendScale(plan: Plan, market: Market): Promise<CliOutput> {
  const orders = plan.rungs.map((r) => request(plan, market, { type: "limit", price: priceWire(r.price, market), tif: "gtc" }, r.size));
  const batch = summarizeBatch(await source.placeOrders(market.venue, orders), orders.map((o) => o.clientId));
  const checks = await Promise.allSettled(batch.unknownIds.map((clientId) => source.orderStatus(market.venue, clientId)));
  const landed = checks.filter((c) => c.status === "fulfilled" && c.value).length;
  const unknown = checks.filter((c) => c.status === "rejected").length;
  const placed = batch.placed + landed;
  if (placed === 0 && unknown === 0 && batch.firstError) throw new CliError(errorText(batch.firstError, market));
  const failed = orders.length - placed - unknown;
  const parts = [`Scale: ${placed} / ${orders.length} placed · ${plan.describe}`];
  if (failed > 0) parts.push(`${failed} failed${batch.firstError ? ` (${batch.firstError.message})` : ""}`);
  if (unknown > 0) parts.push(`${unknown} unconfirmed: check Open orders before placing again`);
  return { ok: placed === orders.length, text: parts.join(". ") };
}

async function sendAlgo(plan: Plan, market: Market): Promise<CliOutput> {
  await source.algoStart({ venue: market.venue, symbol: market.symbol, side: plan.side, size: sizeWire(plan.size, market), reduceOnly: false, kind: algoKind(plan.type, plan.draft) });
  return ok(`Started ${plan.describe}. Track it in the Algos widget.`);
}

function outcome(result: OrderResult, plan: Plan, market: Market): OrderOutcome {
  if (result.status === "filled" || result.status === "partially_filled") playFill();
  return orderOutcome(result, plan.describe, plan.size, `$${formatNumber(result.avgPrice ?? plan.price, market.decimals)}`);
}

/** Sticky toast; CLI trading stays locked until orderStatus settles the order. */
function holdUntilChecked(plan: Plan, market: Market, clientId: string) {
  unconfirmed = plan.describe;
  toast.warning(`${plan.describe}: not confirmed. Check before placing again.`, {
    duration: Infinity,
    action: { label: "Check", onClick: () => void checkOrder(plan, market, clientId) },
  });
}

async function checkOrder(plan: Plan, market: Market, clientId: string) {
  try {
    const result = await source.orderStatus(market.venue, clientId);
    unconfirmed = null;
    if (result === null) return void toast.error(`${plan.describe} didn't go through. Nothing was filled.`);
    const o = outcome(result, plan, market);
    toast[o.level](o.text);
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
    holdUntilChecked(plan, market, clientId);
  }
}

function errorText(err: ErrorDto, market: Market): string {
  const venue = VENUE_LABEL[market.venue];
  switch (err.kind) {
    case "unknown":
      return `${venue} didn't confirm it. Check before placing again.`;
    case "rejected":
      return `Rejected by ${venue}: ${err.message}`;
    case "geo_blocked":
      return `${venue}: not available in your region`;
    case "rate_limited":
      return `${venue} is busy. Try again in a moment.`;
    case "signer":
      return "Touch ID cancelled";
    case "auth":
      return "Connect a wallet to trade";
    case "not_onboarded":
      return err.message;
    default:
      return `Order failed: ${err.message}`;
  }
}
