import { toErrorDto } from "@/data/source";
import { recheckLeg, sizeText, type LegOutcome, type Route, type RouteLeg } from "@/lib/bestVenue";
import { DEFAULT_SLIPPAGE_BPS, stepDecimals, wireTpsl } from "@/lib/trading";
import { VENUE_LABEL, type OrderRequest } from "@/model";
import { sendOrder } from "@/store/journal";
import { sentLeverage } from "../leverage";
import { readVenues } from "./useVenues";

/** `order` goes out at most once: its clientId is what a later check asks the venue about. */
export type SentLeg = { order: OrderRequest; outcome: LegOutcome };

function orderFor({ input }: Route, { market, size }: RouteLeg): OrderRequest {
  const decimals = stepDecimals(market.tick, market.decimals);
  return {
    clientId: crypto.randomUUID(),
    symbol: market.symbol,
    side: input.side === "long" ? "buy" : "sell",
    kind: { type: "market", slippageBps: input.slippageBps ?? DEFAULT_SLIPPAGE_BPS },
    size: { unit: "base", value: sizeText(size, market) },
    reduceOnly: input.reduceOnly,
    leverage: input.reduceOnly ? undefined : sentLeverage(market, input),
    takeProfit: wireTpsl(input.takeProfit, decimals),
    stopLoss: wireTpsl(input.stopLoss, decimals),
  };
}

const recheck = (route: Route, leg: RouteLeg) => recheckLeg(leg, route.input, readVenues([leg.market])[0], Date.now());

async function send(leg: RouteLeg, order: OrderRequest): Promise<SentLeg> {
  try {
    return { order, outcome: { leg, answer: await sendOrder(leg.market.venue, order, "ticket") } };
  } catch (e) {
    return { order, outcome: { leg, error: toErrorDto(e) } };
  }
}

/**
 * Sends each leg once, after a last look at live data. Approved as a whole, legs go out together and
 * only if every one still can. With `approveLeg` (Touch ID on every trade: one approval signs one
 * order) they go one by one, and a leg that doesn't fill stops the rest.
 */
export async function sendRoute(route: Route, approveLeg?: (leg: RouteLeg) => Promise<boolean>): Promise<SentLeg[]> {
  const legs = route.legs.map((leg) => ({ leg, order: orderFor(route, leg) }));
  const reasons = legs.map(({ leg }) => recheck(route, leg));
  if (reasons.some(Boolean)) {
    return legs.map(({ leg, order }, i) => ({ order, outcome: { leg, notSent: reasons[i] ?? "the other order can't go" } }));
  }
  if (!approveLeg) return Promise.all(legs.map(({ leg, order }) => send(leg, order)));
  const sent: SentLeg[] = [];
  let stop: string | null = null;
  for (const { leg, order } of legs) {
    stop ??= (await approveLeg(leg).catch(() => false)) ? recheck(route, leg) : "cancelled";
    if (stop) {
      sent.push({ order, outcome: { leg, notSent: stop } });
      continue;
    }
    const result = await send(leg, order);
    sent.push(result);
    const isFilled = "answer" in result.outcome && result.outcome.answer.status === "filled";
    if (!isFilled) stop = `${VENUE_LABEL[leg.market.venue]} didn't fill`;
  }
  return sent;
}
