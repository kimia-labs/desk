import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { cancelLastOrder, setBreakevenStop } from "@/lib/quickActions";
import { cancelAllOrders, closePosition, plural } from "@/lib/tradeActions";
import { cancelTargets } from "@/lib/venueTwaps";
import { UNKNOWN_LOT, sizeText } from "@/lib/bestVenue";
import { availableFor, DEFAULT_LOT, decimal, floorToStep, heldLeverage, minOrderSize, minOrderText, needsReview, orderOutcome, priceError, sizeError, stepDecimals, type OrderOutcome, type Rung } from "@/lib/trading";
import { VENUE_LABEL, type ErrorDto, type Market, type MarketRef, type OrderAnswer, type OrderRequest, type Position } from "@/model";
import { canTrade, useAccount } from "@/store/account";
import { useCli } from "@/store/cli";
import { holdUnconfirmed, lock, lockKey, unlock, useFlights } from "@/store/flights";
import { sendOrder } from "@/store/journal";
import { STALE_AFTER_MS, findMarket, useMarket } from "@/store/market";
import { marketSlippageBps, useSettings } from "@/store/settings";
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
  typedPriceWarning,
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
type Plan = { type: TicketType; isPostOnly: boolean; side: CliSide; size: number; price: number; limitPrice?: number; draft: AdvancedDraft; rungs: Rung[]; describe: string; priceNote: string | null };

/** One lock per wallet for every CLI widget and key bind: an unconfirmed order holds it until the user checks it. */
const cliLock = () => lockKey("cli", useAccount.getState().wallet.pubkey);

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
      if (cmd.scope === "last") return cancelLast(ctx.market);
      return cancel(cmd.scope === "all" ? undefined : (cmd.symbol ?? requireMarket(ctx.market).symbol));
    case "close":
      return exclusive(() => close(cmd.fraction, ctx.market));
    case "breakeven":
      return exclusive(() => breakeven(ctx.market));
    default:
      return exclusive(() => trade(cmd, ctx));
  }
}

async function exclusive(run: () => Promise<CliOutput>): Promise<CliOutput> {
  const key = cliLock();
  const unconfirmed = () => {
    const flight = useFlights.getState().locks[key]?.flight;
    return flight?.phase === "checking" ? flight : undefined;
  };
  const waiting = unconfirmed();
  if (waiting) throw new CliError(`${waiting.describe} isn't confirmed yet. Check it from its notification first.`);
  if (!lock(key)) throw new CliError("An order is still in flight");
  try {
    return await run();
  } finally {
    if (!unconfirmed()) unlock(key);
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
  if (market.kind !== "perp") throw new CliError("Perps only");
  if (useMarket.getState().feeds[market.venue].status !== "live") throw new CliError(`${VENUE_LABEL[market.venue]} not connected`);
  if (useUi.getState().venueGates[market.venue] === "geo_blocked") throw new CliError("Not available in your region");
  return market;
}

// ---- close / cancel (tradeActions authorize and report through toasts) ----

function heldOn(market: Market): Position {
  const positions = useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [];
  const position = positions.find((p) => p.venue === market.venue && p.symbol === market.symbol);
  if (!position) throw new CliError(`No open ${market.name} position on ${VENUE_LABEL[market.venue]}`);
  return position;
}

async function breakeven(ref: MarketRef | undefined): Promise<CliOutput> {
  const why = await setBreakevenStop(heldOn(perpMarket(ref)), "cli");
  return why ? fail(`Stop not moved: ${why}`) : ok("Stop to breakeven: sent, result in notifications");
}

async function cancelLast(ref: MarketRef | undefined): Promise<CliOutput> {
  requireSigner();
  const { symbol, venue } = requireMarket(ref);
  const orders = useAccount.getState().desk?.venues.filter((v) => venue === "merged" || v.venue === venue).flatMap((v) => v.openOrders) ?? [];
  const why = await cancelLastOrder(orders.filter((o) => o.symbol === symbol), symbol, "cli");
  return why ? fail(why) : ok("Cancel last order: sent, result in notifications");
}

async function close(fraction: number, ref: MarketRef | undefined): Promise<CliOutput> {
  const market = perpMarket(ref);
  const position = heldOn(market);
  await closePosition(position, fraction, "cli");
  return ok(`Close ${Math.round(fraction * 100)}% ${market.name} ${position.side}: sent, result in notifications`);
}

/** symbol undefined = every market. */
async function cancel(symbol: string | undefined): Promise<CliOutput> {
  requireSigner();
  const targets = cancelTargets(useAccount.getState().desk, symbol);
  if (targets.count === 0) return fail(symbol ? `No open ${symbol} orders` : "Nothing to cancel");
  const count = await cancelAllOrders(targets.venues, symbol, "cli");
  return ok(`Cancelled ${plural(count, "order")}`);
}

// ---- orders ----

async function trade(cmd: TradeCommand, ctx: CliContext): Promise<CliOutput> {
  const key = cliLock();
  const market = perpMarket(ctx.market);
  const plan = planTrade(cmd.type === "order" && cmd.isAtBest ? { ...cmd, price: bestPrice(cmd.side, market) } : cmd, market);
  const account = useAccount.getState().desk?.venues.find((v) => v.venue === market.venue);
  // CLI orders carry no leverage: they go at the one the account has on this market
  const held = account?.positions.find((p) => p.symbol === market.symbol);
  const reviewAt = (leverage: number) => needsReview({ kind: "perp", notional: plan.size * plan.price, leverage, reduceOnly: false }, availableFor(account, market.symbol), useSettings.getState());
  let review = reviewAt(heldLeverage(held));
  // large at 1x and nothing held: only then is the venue's own setting worth waiting for
  if (review.pct !== undefined && !held) review = reviewAt(heldLeverage(held, await venueLeverage(market)));
  if ((review.review || plan.priceNote) && !(await ctx.confirm(reviewPrompt(plan, review.pct)))) return fail("Cancelled");
  if (!(await authorize(plan.describe))) return fail("Touch ID cancelled");
  // the prompt can wait for minutes: what was read for one wallet must not go out from another
  if (cliLock() !== key) return fail("The wallet changed. Nothing was sent.");
  try {
    return await SEND[TYPE_INFO[plan.type].route](plan, market);
  } catch (e) {
    if (e instanceof CliError) throw e;
    throw new CliError(errorText(toErrorDto(e), market));
  }
}

const LEVERAGE_WAIT_MS = 1_500;

/** The account's setting on this market; null when the venue has none or doesn't answer in time. */
const venueLeverage = (market: Market) =>
  Promise.race([source.leverage(market.venue, market.symbol).catch(() => null), new Promise<null>((resolve) => setTimeout(resolve, LEVERAGE_WAIT_MS, null))]);

const reviewPrompt = ({ describe, priceNote }: Plan, pct: number | undefined) =>
  [pct !== undefined && `Large order: ${Math.round(pct)}% of available`, priceNote && `Check the price. ${priceNote}`, pct === undefined && !priceNote ? `Review: ${describe}` : describe].filter(Boolean).join(". ");

function ticketType(cmd: TradeCommand): TicketType {
  if (cmd.type === "order") return cmd.price === undefined ? "market" : "limit";
  return cmd.type;
}

function draftFor(cmd: TradeCommand): AdvancedDraft {
  if (cmd.type === "scale") return { ...DEFAULT_DRAFT, lots: String(cmd.count), priceA: String(cmd.from), priceB: String(cmd.to) };
  if (cmd.type === "twap") return { ...DEFAULT_DRAFT, minutes: String(cmd.minutes) };
  return DEFAULT_DRAFT;
}

/** Best price on the other side of the book, else last; 0 = no price yet. */
function takerPrice(side: CliSide, market: Market): number {
  const { books, tickers } = useMarket.getState();
  const book = books[market.id];
  return (side === "buy" ? book?.asks : book?.bids)?.[0]?.price ?? tickers[market.id]?.last ?? 0;
}

/** Where an order on this side rests first in line. */
function bestPrice(side: CliSide, market: Market): number {
  const book = useMarket.getState().books[market.id];
  const best = (side === "buy" ? book?.bids : book?.asks)?.[0]?.price;
  if (!book || !best || Date.now() - book.updatedAt > STALE_AFTER_MS) throw new CliError(`Waiting for a live ${market.name} price`);
  return best;
}

/** Ticket's reference price: limit price, ladder midpoint, else the taker side of the book or last. */
function referencePrice(cmd: TradeCommand, market: Market): number {
  if (cmd.type === "order" && cmd.price !== undefined) return cmd.price;
  if (cmd.type === "scale") return (cmd.from + cmd.to) / 2;
  const price = takerPrice(cmd.side, market);
  if (!(price > 0)) throw new CliError(`Waiting for a ${market.name} price`);
  return price;
}

function planTrade(cmd: TradeCommand, market: Market): Plan {
  const type = ticketType(cmd);
  const draft = draftFor(cmd);
  const reference = referencePrice(cmd, market);
  const limitPrice = cmd.type === "order" ? cmd.price : undefined;
  const offTick = limitPrice === undefined ? null : priceError(limitPrice, market.tick);
  if (offTick) throw new CliError(offTick);
  // a USD size is cut to whole size steps, so what is described is what is sent
  const size = cmd.size.unit === "base" ? cmd.size.value : floorToStep(cmd.size.value / reference, market.lot ?? UNKNOWN_LOT);
  const lot = market.lot ?? DEFAULT_LOT;
  const lowest = cmd.type === "scale" ? Math.min(cmd.from, cmd.to) : reference;
  const minOrder = minOrderSize(market, lowest);
  if (size < minOrder) throw new CliError(minOrderText(minOrder, market.symbol, lowest));
  const offLot = sizeError(size, { minOrder, lot: market.lot, symbol: market.symbol });
  if (offLot) throw new CliError(offLot);
  const last = useMarket.getState().tickers[market.id]?.last ?? 0;
  const typeError = draftError(type, draft, { venue: market.venue, size, minOrder, side: cmd.side, last });
  if (typeError) throw new CliError(typeError);
  const rungs = ladderFor(type, draft, { side: cmd.side, size, quote: last, tick: market.tick, lot, minOrder, venue: market.venue });
  const ladderProblem = rungError(rungs, minOrder) ?? (type === "scale" && rungs.length === 0 ? "Ladder isn't ready" : null);
  if (ladderProblem) throw new CliError(ladderProblem);
  const priceNote = typedPriceWarning(type, draft, { side: cmd.side, limitPrice: limitPrice ?? 0, taker: takerPrice(cmd.side, market), last });
  return { type, isPostOnly: cmd.type === "order" && cmd.isAtBest === true, side: cmd.side, size, price: ladderAverage(rungs) || reference, limitPrice, draft, rungs, describe: describe(type, cmd.side, size, market, limitPrice), priceNote };
}

/** "TWAP Long 1.5 SOL on Phoenix", "Long 1 SOL @ 150.00 on Pacifica" (ticket wording). */
function describe(type: TicketType, side: CliSide, size: number, market: Market, limitPrice?: number) {
  const verb = TYPE_INFO[type].route === "single" ? "" : `${TYPE_INFO[type].name} `;
  const at = limitPrice === undefined ? "" : ` @ ${formatNumber(limitPrice, market.decimals)}`;
  return `${verb}${side === "buy" ? "Long" : "Short"} ${sizeText(size, market)} ${market.symbol}${at} on ${VENUE_LABEL[market.venue]}`;
}

const priceWire = (price: number, market: Market) => decimal(price, stepDecimals(market.tick, market.decimals));

function request(plan: Plan, market: Market, kind: OrderRequest["kind"], size: number): OrderRequest {
  return { clientId: crypto.randomUUID(), symbol: market.symbol, side: plan.side, kind, size: { unit: "base", value: sizeText(size, market) }, reduceOnly: false };
}

const SEND: Record<Route, (plan: Plan, market: Market) => Promise<CliOutput>> = {
  single: sendSingle,
  batch: sendScale,
  algo: sendAlgo,
};

async function sendSingle(plan: Plan, market: Market): Promise<CliOutput> {
  const kind: OrderRequest["kind"] =
    plan.limitPrice === undefined ? { type: "market", slippageBps: marketSlippageBps() } : { type: "limit", price: priceWire(plan.limitPrice, market), tif: plan.isPostOnly ? "post_only" : "gtc" };
  const order = request(plan, market, kind, plan.size);
  const key = cliLock();
  try {
    const o = outcome(await sendOrder(market.venue, order, "cli"), plan, market);
    return { ok: o.level !== "error", text: o.text };
  } catch (e) {
    if (toErrorDto(e).kind === "unknown") {
      const formatPrice = (p: number) => `$${formatNumber(p, market.decimals)}`;
      holdUnconfirmed(key, { clientId: order.clientId, venue: market.venue, phase: "checking", since: Date.now(), describe: plan.describe, requested: plan.size, price: plan.price, formatPrice });
    }
    throw e;
  }
}

/** Every rung in one placeOrders call; unconfirmed rungs are checked once, never re-sent (ticket's sendScale). */
async function sendScale(plan: Plan, market: Market): Promise<CliOutput> {
  const orders = plan.rungs.map((r) => request(plan, market, { type: "limit", price: priceWire(r.price, market), tif: "gtc" }, r.size));
  const batch = summarizeBatch(await source.placeOrders(market.venue, orders, "cli"), orders.map((o) => o.clientId));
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
  await source.algoStart({ venue: market.venue, symbol: market.symbol, side: plan.side, size: sizeText(plan.size, market), reduceOnly: false, kind: algoKind(plan.type, plan.draft) });
  return ok(`Started ${plan.describe}. Track it in the Algos widget.`);
}

function outcome(result: OrderAnswer, plan: Plan, market: Market): OrderOutcome {
  if (result.status === "filled" || result.status === "partially_filled") playFill();
  return orderOutcome(result, plan.describe, plan.size, `$${formatNumber(result.avgPrice ?? plan.price, market.decimals)}`);
}

function errorText(err: ErrorDto, market: Market): string {
  const venue = VENUE_LABEL[market.venue];
  switch (err.kind) {
    case "unknown":
      return `${venue} didn't confirm it. Check before placing again.`;
    case "rejected":
      return `Rejected on ${venue}: ${err.message}`;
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
