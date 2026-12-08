import { useRef, useState } from "react";
import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { formatNumber } from "@/lib/format";
import { playFill } from "@/lib/sound";
import { authorize } from "@/lib/touchId";
import { needsReview, orderOutcome } from "@/lib/trading";
import { VENUE_LABEL, type ErrorDto, type Market, type OrderResult } from "@/model";
import { useAccount } from "@/store/account";
import { useMarket } from "@/store/market";
import { useSettings } from "@/store/settings";
import { useUi } from "@/store/ui";
import { describeOrder, minOrder, perpPosition, toRequest, type DomOrder } from "./actions";

// The DOM's order path, the Order ticket's safety rules (BracketForm's copy: the ticket's are private):
// block reasons, needsReview, Touch ID, one order at a time, and an unconfirmed order is never re-sent:
// it locks the DOM until the user checks it via orderStatus.

export type ConfirmRequest = { title: string; description: string; confirmLabel: string; onConfirm: () => void };

/** "checking": venue never confirmed; locked until orderStatus settles it. */
type Flight = { clientId: string; phase: "sending" | "checking"; describe: string; requested: number; price?: number };

/** DOM orders carry no leverage (venue default), so review assumes 1x: margin = notional (like the CLI). */
const REVIEW_LEVERAGE = 1;
const RATE_LIMIT_FALLBACK_MS = 5_000;
const IN_FLIGHT = "An order is still in flight";

function reviewText(describe: string, pct: number | undefined) {
  return pct === undefined ? describe : `${describe}. Uses ${Math.round(pct)}% of your available balance.`;
}

export function useClickTrader(market: Market, confirm: (r: ConfirmRequest) => void) {
  const wallet = useAccount((s) => s.wallet);
  const availableUsd = useAccount((s) => s.desk?.venues.find((v) => v.venue === market.venue)?.availableUsd);
  const feed = useMarket((s) => s.feeds[market.venue]);
  const gate = useUi((s) => s.venueGates[market.venue]);
  const [flight, setFlight] = useState<Flight | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const busy = useRef(false);
  const venue = VENUE_LABEL[market.venue];

  /** Ticket's blockReason, market-level checks; reduce-only may still go out when geo-blocked. */
  function blockReason(reduce: boolean): string | null {
    if (wallet.kind === "none") return "Connect a wallet to trade";
    if (wallet.kind === "watch_only") return "Watch-only wallet can't sign";
    if (market.isolatedOnly) return "Isolated-margin market, not supported yet";
    if (feed.status !== "live") return `${venue} not connected`;
    if (gate === "geo_blocked" && !reduce) return "Not available in your region";
    if (gate && gate !== "geo_blocked") return `Set up ${venue} in the Order ticket first`;
    return null;
  }

  function orderBlock(order: DomOrder): string | null {
    if (order.size < minOrder(market)) return `Size is below the minimum ${minOrder(market)} ${market.symbol}`;
    if (!order.reduce) return null;
    const positions = useAccount.getState().desk?.venues.flatMap((v) => v.positions) ?? [];
    const position = perpPosition(positions, market);
    const reducing = order.side === "buy" ? "short" : "long";
    if (position?.side !== reducing) return "No position to reduce";
    return order.size > position.size ? "Size exceeds position" : null;
  }

  function place(order: DomOrder, referencePrice: number) {
    if (busy.current || flight) return void toast.info(IN_FLIGHT);
    const reason = blockReason(order.reduce) ?? orderBlock(order);
    if (reason) return void toast.error(reason);
    const describe = describeOrder(order, market);
    const settings = useSettings.getState();
    const notional = order.size * (order.price ?? referencePrice);
    const review = needsReview({ kind: "perp", notional, leverage: REVIEW_LEVERAGE, reduceOnly: order.reduce }, availableUsd, settings);
    if (!review.review) return void execute(order, describe);
    confirm({ title: "Review order", description: reviewText(describe, review.pct), confirmLabel: "Place order", onConfirm: () => void execute(order, describe) });
  }

  const settle = () => {
    setFlight(null);
    busy.current = false;
  };

  async function execute(order: DomOrder, describe: string) {
    if (busy.current) return void toast.info(IN_FLIGHT);
    busy.current = true;
    if (!(await authorize(describe))) {
      busy.current = false;
      return void toast.info("Touch ID cancelled");
    }
    const request = toRequest(order, market);
    const sent: Flight = { clientId: request.clientId, phase: "sending", describe, requested: order.size, price: order.price };
    setFlight(sent);
    try {
      report(await source.placeOrder(market.venue, request), sent);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind === "unknown") return setFlight({ ...sent, phase: "checking" });
      settle();
      onError(err);
    }
  }

  /** Manual only: ask the venue what became of the unconfirmed order. */
  async function check() {
    if (!flight || refreshing) return;
    setRefreshing(true);
    try {
      const result = await source.orderStatus(market.venue, flight.clientId);
      if (result === null) toast.error(`Order didn't go through: ${flight.describe}. Nothing was filled.`);
      else report(result, flight);
      settle();
    } catch (e) {
      const err = toErrorDto(e);
      if (err.kind !== "unknown") toast.error(`Couldn't check the order: ${err.message}`);
    } finally {
      setRefreshing(false);
    }
  }

  function report(result: OrderResult, f: Flight) {
    const price = result.avgPrice ?? f.price;
    const at = price === undefined ? "market" : formatNumber(price, market.decimals);
    const o = orderOutcome(result, f.describe, f.requested, at);
    toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
    if (result.status === "filled" || result.status === "partially_filled") playFill();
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
        return toast.error(`Rejected by ${venue}: ${err.message}`, { duration: Infinity });
      default:
        return toast.error(`Order failed: ${err.message}`, { duration: Infinity });
    }
  }

  /** Position / cancel actions (tradeActions authorize + report): one at a time, after the same blocks. */
  async function run(action: () => Promise<unknown>) {
    if (busy.current) return void toast.info(IN_FLIGHT);
    const reason = blockReason(true);
    if (reason) return void toast.error(reason);
    busy.current = true;
    try {
      await action();
    } finally {
      busy.current = false;
    }
  }

  return { flight, refreshing, place, check, run };
}
