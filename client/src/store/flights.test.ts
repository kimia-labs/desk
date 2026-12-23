import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { toast } from "sonner";
import type { Flight } from "./flights";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  // sonner dismisses on the next frame
  requestAnimationFrame: (f: () => void) => setTimeout(f, 0),
  cancelAnimationFrame: clearTimeout,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const sources = await import("@/data/source");
const { useAccount } = await import("@/store/account");
const { announce, checkFlight, holdUnconfirmed, isLocked, lock, lockKey, unlock, useFlights } = await import("./flights");

const KEY = lockKey("ticket-1", "walletA");
const flight = (over: Partial<Flight> = {}): Flight => ({
  clientId: "c1", venue: "phoenix", phase: "sending", since: 0, describe: "Long 1 SOL on Phoenix", requested: 1, formatPrice: String, ...over,
});
const filled = { clientId: "c1", venueOrderId: "1", status: "filled" as const, filledSize: 1, avgPrice: 150, txSignature: null, message: null };
const toasts = () => toast.getToasts().flatMap((t) => ("title" in t && typeof t.title === "string" ? [t.title] : []));
const wallet = (pubkey: string) => useAccount.setState((s) => ({ wallet: { ...s.wallet, pubkey } }));

let original: typeof sources.source.orderStatus;
let answer: () => Promise<typeof filled | null>;
beforeAll(async () => {
  await sources.initSource("mock");
  original = sources.source.orderStatus;
  sources.source.orderStatus = () => answer();
});
afterAll(() => void (sources.source.orderStatus = original));
beforeEach(() => {
  toast.dismiss();
  wallet("walletA");
  useFlights.setState({ locks: {} });
});

test("the lock outlives the widget: a second send is refused until the order is settled", async () => {
  expect(lock(KEY)).toBe(true);
  expect(lock(KEY)).toBe(false);
  holdUnconfirmed(KEY, flight());
  // nothing mounted holds this state: a ticket that comes back reads it from here
  expect(useFlights.getState().locks[KEY].flight).toMatchObject({ clientId: "c1", phase: "checking" });
  expect(toasts()).toContain("Long 1 SOL on Phoenix: not confirmed. Check it before you place it again.");

  let landed = 0;
  useFlights.setState((s) => ({ locks: { [KEY]: { ...s.locks[KEY], flight: { ...s.locks[KEY].flight!, onLanded: () => landed++ } } } }));
  answer = async () => filled;
  await checkFlight(KEY);
  expect(toasts()).toContain("Filled Long 1 SOL on Phoenix @ 150");
  expect([isLocked(KEY), landed]).toEqual([false, 1]);
});

test("still unknown keeps the lock; not there says nothing was filled", async () => {
  lock(KEY);
  holdUnconfirmed(KEY, flight());
  answer = () => Promise.reject({ kind: "unknown", message: "timeout" });
  await checkFlight(KEY);
  expect(useFlights.getState().locks[KEY]).toMatchObject({ isChecking: false, flight: { phase: "checking" } });
  answer = async () => null;
  await checkFlight(KEY);
  expect(isLocked(KEY)).toBe(false);
  expect(toasts()).toContain("Order didn't go through: Long 1 SOL on Phoenix. Nothing was filled.");
});

test("another wallet has its own lock and can't check this one's order", async () => {
  lock(KEY);
  holdUnconfirmed(KEY, flight());
  let asked = 0;
  answer = async () => (asked++, null);
  wallet("walletB");
  expect(isLocked(lockKey("ticket-1", "walletB"))).toBe(false);
  await checkFlight(KEY);
  expect([asked, isLocked(KEY)]).toEqual([0, true]);
});

test("legs of a split are checked one after the other", async () => {
  lock(KEY);
  holdUnconfirmed(KEY, flight({ waiting: [flight({ clientId: "c2", describe: "Long 2 SOL on Pacifica" })] }));
  answer = async () => null;
  await checkFlight(KEY);
  expect(useFlights.getState().locks[KEY].flight).toMatchObject({ clientId: "c2", phase: "checking" });
  await checkFlight(KEY);
  expect(isLocked(KEY)).toBe(false);
});

test("a rejected answer never clears the ticket", () => {
  let landed = 0;
  announce({ ...filled, status: "rejected" as never, filledSize: 0, avgPrice: null as never }, flight({ onLanded: () => landed++ }));
  expect(landed).toBe(0);
  unlock(KEY);
});

test("a fill the venue left without its stop-loss warns, and still counts as landed", () => {
  const landed: unknown[] = [];
  const message = "The position has NO stop-loss";
  announce({ ...filled, message } as never, flight({ label: "Long 1 SOL", onLanded: (r) => landed.push(r.message) }));
  expect(toasts()).toContain(`Filled Long 1 SOL @ 150 · Phoenix. ${message}`);
  expect(landed).toEqual([message]);
});
