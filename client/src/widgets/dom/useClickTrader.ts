import { toast } from "sonner";
import { toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { authorize } from "@/lib/touchId";
import { availableFor, heldLeverage, minOrderText, needsReview, priceWarning } from "@/lib/trading";
import { VENUE_LABEL, type ErrorDto, type Market } from "@/model";
import { useAccount } from "@/store/account";
import { announce, checkFlight, holdUnconfirmed, isLocked, lock, lockKey, setFlight, unlock, useFlights, type Flight } from "@/store/flights";
import { sendOrder } from "@/store/journal";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { useVenueLeverage } from "@/widgets/order-ticket/leverage";
import { describeOrder, minOrder, perpPosition, toRequest, type DomOrder } from "./actions";

// The DOM's order path, the Order ticket's safety rules (BracketForm's copy: the ticket's are private):
// block reasons, needsReview, Touch ID, one order at a time, and an unconfirmed order is never re-sent:
// it locks the DOM until the user checks it via orderStatus.

export type ConfirmRequest = { title: string; description: string; confirmLabel: string; onConfirm: () => void };

const RATE_LIMIT_FALLBACK_MS = 5_000;
const IN_FLIGHT = "An order is still in flight";

function reviewText(describe: string, pct: number | undefined, priceNote: string | null) {
  const parts = [describe, priceNote, pct !== undefined && `Uses ${Math.round(pct)}% of your available balance`].filter(Boolean);
  return parts.length === 1 ? describe : `${parts.join(". ")}.`;
}

export function useClickTrader(id: string, market: Market, confirm: (r: ConfirmRequest) => void) {
  const wallet = useAccount((s) => s.wallet);
  const availableUsd = useAccount((s) => availableFor(s.desk?.venues.find((v) => v.venue === market.venue), market.symbol));
  const feed = useMarket((s) => s.feeds[market.venue]);
  const gate = useUi((s) => s.venueGates[market.venue]);
  const key = lockKey(id, wallet.pubkey);
  const held = useFlights((s) => s.locks[key]);
  const venueLeverage = useVenueLeverage(market, wallet.kind === "key", held === undefined);
  const venue = VENUE_LABEL[market.venue];

  /** Ticket's blockReason, market-level checks; reduce-only may still go out when geo-blocked. */
  function blockReason(reduce: boolean): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (feed.status !== "live") return `${venue} not connected`;
    if (gate === "geo_blocked" && !reduce) return "Not available in your region";
    if (gate && gate !== "geo_blocked") return `Set up ${venue} in the Order ticket first`;
    return null;
  }

  const heldPosition = () => perpPosition(useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [], market);

  function orderBlock(order: DomOrder, price: number): string | null {
    const least = minOrder(market, order.reduce ? 0 : price);
    if (order.size < least) return minOrderText(least, market.symbol, price);
    if (!order.reduce) return null;
    const position = heldPosition();
    const reducing = order.side === "buy" ? "short" : "long";
    if (position?.side !== reducing) return "No position to reduce";
    return order.size > position.size ? "Size exceeds position" : null;
  }

  function place(order: DomOrder, referencePrice: number) {
    if (isLocked(key)) return void toast.info(IN_FLIGHT);
    const reason = blockReason(order.reduce) ?? orderBlock(order, order.price ?? referencePrice);
    if (reason) return void toast.error(reason);
    const describe = describeOrder(order, market);
    const settings = useSettings.getState();
    const notional = order.size * (order.price ?? referencePrice);
    const review = needsReview({ kind: "perp", notional, leverage: heldLeverage(heldPosition(), venueLeverage), reduceOnly: order.reduce }, availableUsd, settings);
    const book = useMarket.getState().books[market.id];
    const taker = (order.side === "buy" ? book?.asks : book?.bids)?.[0]?.price ?? useMarket.getState().tickers[market.id]?.last ?? 0;
    const priceNote = order.price === undefined ? null : priceWarning({ side: order.side, price: order.price, market: taker });
    if (!review.review && !priceNote) return void execute(order, describe);
    confirm({ title: "Review order", description: reviewText(describe, review.pct, priceNote), confirmLabel: "Place order", onConfirm: () => void execute(order, describe) });
  }

  async function execute(order: DomOrder, describe: string) {
    if (!lock(key)) return void toast.info(IN_FLIGHT);
    if (!(await authorize(describe).catch(() => false))) {
      unlock(key);
      return void toast.info("Touch ID cancelled");
    }
    const request = toRequest(order, market);
    const sent: Flight = {
      clientId: request.clientId,
      venue: market.venue,
      phase: "sending",
      since: Date.now(),
      describe,
      requested: order.size,
      price: order.price,
      formatPrice: (p) => formatNumber(p, market.decimals),
    };
    setFlight(key, sent);
    try {
      announce(await sendOrder(market.venue, request, "ladder"), sent);
      unlock(key);
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return holdUnconfirmed(key, sent);
      unlock(key);
      onError(err);
    }
  }

  function onError(err: ErrorDto) {
    switch (err.kind) {
      case "geo_blocked":
        useUi.getState().setVenueGate(market.venue, "geo_blocked");
        return toast.error(`${venue}: not available in your region`);
      case "not_onboarded":
        useUi.getState().setVenueGate(market.venue, "not_onboarded");
        return toast.info(err.message);
      case "rate_limited":
        return toast.warning(`${venue} is busy. Try again in ${Math.ceil((err.retryAfterMs ?? RATE_LIMIT_FALLBACK_MS) / 1000)}s.`);
      case "signer":
        return toast.info("Touch ID cancelled");
      case "rejected":
        return toast.error(`Rejected on ${venue}: ${err.message}`, { duration: Infinity });
      default:
        return toast.error(`Order failed: ${err.message}`, { duration: Infinity });
    }
  }

  /** Position / cancel actions (tradeActions authorize + report): one at a time, after the same blocks. */
  async function run(action: () => Promise<unknown>) {
    if (isLocked(key)) return void toast.info(IN_FLIGHT);
    const reason = blockReason(true);
    if (reason) return void toast.error(reason);
    lock(key);
    try {
      await action();
    } finally {
      unlock(key);
    }
  }

  return { flight: held?.flight ?? null, refreshing: held?.isChecking ?? false, place, check: () => checkFlight(key), run };
}
