import { source, toErrorDto } from "@/data/source";
import type { OrderFrom } from "@/gen";
import { asksPasswordPerSend } from "@/lib/touchId";
import { formatNumber } from "@/lib/format";
import { pairCoin } from "@/lib/pairs";
import { approved, cancelOn, closeEach, isCancellable } from "@/lib/tradeActions";
import { twapName } from "@/lib/venueTwaps";
import { VENUE_LABEL, type Position, type Venue, type VenueAccount } from "@/model";
import { useAccount } from "@/store/account";
import { putPair } from "@/store/pairs";

// "Flatten everything": every venue on its own, so one that fails or hangs holds up no other.

const VERIFY_TRIES = 3;
const VERIFY_EVERY_MS = 1_500;

/** A resolved win is claimed, not sold. */
export const isSellable = (p: Position) => p.kind === "perp" || (p.kind === "prediction" && !p.claimable);

/** null: no account there. Rejects when the venue can't be read. */
async function fresh(venue: Venue): Promise<VenueAccount | null> {
  try {
    return await source.account(venue);
  } catch (e) {
    if (toErrorDto(e).kind === "not_onboarded") return null;
    throw e;
  }
}

async function flattenVenue(venue: Venue, from: OrderFrom) {
  // unreadable: go by what the screen last showed
  const shown = () => useAccount.getState().desk?.venues.find((v) => v.venue === venue) ?? null;
  const before = await fresh(venue).catch(shown);
  if (!before) return;
  const reason = `Cancel all orders on ${VENUE_LABEL[venue]}`;
  // first: a resting order could fill after the close
  if ((before.openOrders.some(isCancellable) || before.twaps?.length) && (await approved(reason))) await cancelOn(venue, reason, undefined, from);
  const after = await fresh(venue).catch(shown);
  await closeEach(after?.positions.filter(isSellable) ?? [], from);
}

/** After the perps: a pair's perp leg is gone by then, what is left is its spot leg. */
async function closePairs() {
  const held = (await source.pairs().catch(() => [])).filter((p) => p.status === "open" || p.status === "unhedged");
  for (const p of held) await source.pairClose(p.id).then(putPair, () => {});
}

/** What the venues, read again, still hold. */
async function leftOver(venues: Venue[]): Promise<string[]> {
  const perVenue = venues.map(async (venue) => {
    const on = `on ${VENUE_LABEL[venue]}`;
    try {
      const account = await fresh(venue);
      return [
        ...(account?.positions.filter(isSellable) ?? []).map((p) => `${formatNumber(p.size, 4)} ${p.symbol} ${p.side} ${on}`),
        ...(account?.openOrders.filter(isCancellable) ?? []).map((o) => `order: ${o.side} ${formatNumber(o.size, 4)} ${o.symbol} ${on}`),
        ...(account?.twaps ?? []).map((t) => `${twapName(t)} ${on}`),
      ];
    } catch {
      return [`${VENUE_LABEL[venue]} can't be read, check it yourself`];
    }
  });
  const pairs = source.pairs().then(
    (all) => all.filter((p) => !["closed", "failed"].includes(p.status)).map((p) => `${pairCoin(p)} pair: ${p.message ?? p.status}`),
    () => ["pairs can't be read"],
  );
  return (await Promise.all([...perVenue, pairs])).flat();
}

/** Cancels, closes and sells on every venue, closes pairs, then lists what is still open. Algos and strategies must be stopped before. */
export async function flattenEverything(from: OrderFrom = "panic"): Promise<string[]> {
  const venues = useAccount.getState().desk?.venues.map((v) => v.venue) ?? [];
  const settle = (venue: Venue) => flattenVenue(venue, from).catch(() => {}); // the check below reports it
  if (asksPasswordPerSend()) {
    // one password dialog at a time
    for (const venue of venues) await settle(venue);
  } else {
    await Promise.all(venues.map(settle));
  }
  await closePairs();
  let left = await leftOver(venues);
  // a venue's account can lag its own fills
  for (let i = 1; i < VERIFY_TRIES && left.length > 0; i++) {
    await new Promise((resolve) => setTimeout(resolve, VERIFY_EVERY_MS));
    left = await leftOver(venues);
  }
  return left;
}
