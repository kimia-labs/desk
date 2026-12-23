import { create } from "zustand";
import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";
import { playFill } from "@/lib/sound";
import { filledOutcome, orderOutcome, tookText } from "@/lib/trading";
import { VENUE_LABEL, type OrderAnswer, type Venue } from "@/model";
import { useAccount } from "@/store/account";
import { record } from "@/store/journal";
import { useUi } from "@/store/ui";

// One order at a time per ticket or DOM. The lock lives here, not in the widget: only the active
// board is mounted, and an order must stay locked, and be announced, while another board shows.

export type Flight = {
  clientId: string;
  venue: Venue;
  /** "checking": the venue never confirmed it. It may have landed, so it is checked and never sent again. */
  phase: "sending" | "checking";
  since: number;
  /** captured at click: the toast describes what was sent, not the current inputs */
  describe: string;
  /** short "Long 1.5 SOL" for the fill toast; none = `describe` */
  label?: string;
  requested: number;
  /** shown when the venue gives no fill price */
  price?: number;
  formatPrice: (price: number) => string;
  /** The order landed: a ticket still on screen clears what was sent. */
  onLanded?: (result: OrderAnswer) => void;
  /** other legs of a split the venue never confirmed: checked one after the other */
  waiting?: Flight[];
};
type Lock = { wallet?: string; flight: Flight | null; isChecking: boolean };

export const useFlights = create<{ locks: Record<string, Lock> }>()(() => ({ locks: {} }));

/** Per wallet: the next wallet's ticket is free, and going back shows the lock again. */
export const lockKey = (widgetId: string, wallet: string | undefined) => `${wallet ?? ""}:${widgetId}`;
const lockOf = (key: string): Lock | undefined => useFlights.getState().locks[key];
export const isLocked = (key: string) => lockOf(key) !== undefined;

/** Takes the lock; false when an order or action already holds it. */
export function lock(key: string): boolean {
  if (isLocked(key)) return false;
  const wallet = useAccount.getState().wallet.pubkey;
  useFlights.setState((s) => ({ locks: { ...s.locks, [key]: { wallet, flight: null, isChecking: false } } }));
  return true;
}

export function unlock(key: string): void {
  useFlights.setState((s) => {
    const { [key]: _, ...locks } = s.locks;
    return { locks };
  });
}

const patchLock = (key: string, patch: Partial<Lock>) =>
  useFlights.setState((s) => (s.locks[key] ? { locks: { ...s.locks, [key]: { ...s.locks[key], ...patch } } } : s));

export const setFlight = (key: string, flight: Flight) => patchLock(key, { flight });

/** The venue never confirmed: stay locked and say so, wherever the trader is now. */
export function holdUnconfirmed(key: string, flight: Flight): void {
  setFlight(key, { ...flight, phase: "checking", since: Date.now() });
  toast.warning(`${flight.describe}: not confirmed. Check it before you place it again.`, {
    id: flight.clientId,
    duration: Infinity,
    action: {
      label: "Check",
      onClick: (e) => {
        // stays open until the order is settled
        e.preventDefault();
        void checkFlight(key);
      },
    },
  });
}

/** Manual only: ask the venue what became of the unconfirmed order. */
export async function checkFlight(key: string): Promise<void> {
  const held = lockOf(key);
  const flight = held?.flight;
  if (flight?.phase !== "checking" || held?.isChecking) return;
  // another wallet's account has no such order, which would read as "nothing was filled"
  if (useAccount.getState().wallet.pubkey !== held?.wallet) return void toast.info("Switch back to the wallet that sent this order to check it");
  patchLock(key, { isChecking: true });
  try {
    const result = await source.orderStatus(flight.venue, flight.clientId);
    toast.dismiss(flight.clientId);
    if (result === null) toast.error(`Order didn't go through: ${flight.describe}. Nothing was filled.`, { duration: Infinity });
    else announce(result, flight);
    const [next, ...waiting] = flight.waiting ?? [];
    if (next) holdUnconfirmed(key, { ...next, waiting });
    else unlock(key);
  } catch (e) {
    const err = toErrorDto(e);
    if (err.kind === "unknown") toast.warning("Still not confirmed. Try again in a moment.");
    else toast.error(`Couldn't check the order: ${err.message}`);
    setFlight(key, { ...flight, since: Date.now() });
  } finally {
    patchLock(key, { isChecking: false });
  }
}

/** Toast, sound and journal for a venue's answer. */
export function announce(result: OrderAnswer, f: Flight): void {
  // the venue answered: whatever gated it this session no longer holds
  if (useUi.getState().venueGates[f.venue]) useUi.getState().setVenueGate(f.venue, null);
  const price = result.avgPrice ?? f.price;
  const at = price === undefined ? "market" : f.formatPrice(price);
  const o =
    result.status === "filled" && f.label
      ? filledOutcome({ level: "success", text: `Filled ${f.label} @ ${at} · ${VENUE_LABEL[f.venue]}${tookText(result)}` }, result.message)
      : orderOutcome(result, f.describe, f.requested, at);
  toast[o.level](o.text, o.level === "error" ? { duration: Infinity } : undefined);
  record(result);
  if (result.status === "filled" || result.status === "partially_filled") playFill();
  // a fill without its stop-loss reads as an error, but it did land: the size must not stay for a second send
  if (o.level !== "error" || result.filledSize > 0) f.onLanded?.(result);
}
