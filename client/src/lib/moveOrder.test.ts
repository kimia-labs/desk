import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import type { MoveOutcome } from "@/gen";
import type { OpenOrder, OrderRequest } from "@/model";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const data = await import("@/data/source");
const { toast } = await import("sonner");
const { useAccount } = await import("@/store/account");
const { useJournal } = await import("@/store/journal");
const { useSession } = await import("@/store/session");
const { moveBlock, moveNote, moveOrder, replacementOrder } = await import("./moveOrder");
const { typedChange } = await import("@/components/OrderEditor");

const SOL = { symbol: "SOL", tick: 0.01, decimals: 2, lot: 0.1 };
const quote = { taker: 200, last: 200 };
const order = (extra: Partial<OpenOrder> = {}): OpenOrder => ({
  venue: "phoenix", symbol: "SOL", side: "buy", price: 195, size: 2, status: "open", orderType: "limit", venueOrderId: "o1", reduceOnly: false, terms: { postOnly: false }, ...extra,
});
const stop = (extra: Partial<OpenOrder> = {}) => order({ venue: "hyperliquid", orderType: "stop_market", price: undefined, triggerPrice: 210, ...extra });

let restore: () => void;
let sent: { old: string; left: number; req: OrderRequest }[] = [];
let answer: () => Promise<MoveOutcome>;
beforeAll(async () => {
  await data.initSource("mock");
  const [source, original] = [data.source, { ...data.source }];
  const [account, session, journal] = [useAccount.getState(), useSession.getState(), useJournal.getState()];
  restore = () => {
    Object.assign(source, original);
    useAccount.setState(account, true);
    useSession.setState(session, true);
    useJournal.setState(journal, true);
  };
  useSession.setState({ mode: { mode: "session", minutes: null }, isUnlocked: true });
  source.moveOrder = async (_venue, old, left, req) => (sent.push({ old, left, req }), answer());
});
afterAll(() => restore());
beforeEach(() => {
  sent = [];
  toast.dismiss();
});
const lastToast = () => {
  const t = toast.getHistory().at(-1) as { title?: string; type?: string };
  return { type: t.type, text: String(t.title) };
};

test("a moved order keeps its side, post-only and TP/SL, or isn't moved", () => {
  const terms = { postOnly: true, takeProfit: { triggerPrice: "220", limitPrice: "219" }, stopLoss: { triggerPrice: "180", limitPrice: null } };
  expect(moveBlock(order({ terms }), { price: 190 }, SOL, quote)).toBeNull();
  expect(replacementOrder(order({ terms }), { price: 190 }, SOL)).toMatchObject({
    side: "buy", kind: { type: "limit", price: "190", tif: "post_only" }, size: { unit: "base", value: "2" }, takeProfit: terms.takeProfit, stopLoss: terms.stopLoss,
  });
  expect(replacementOrder(order(), { size: 1.5 }, SOL)).toMatchObject({ kind: { price: "195", tif: "gtc" }, size: { value: "1.5" } });
  // past its own stop, unknown terms, a post-only that would fill, off the tick or lot
  expect(moveBlock(order({ terms }), { price: 175 }, SOL, quote)).toBe("Stop loss must be below entry");
  expect(moveBlock(order({ terms: undefined }), { price: 190 }, SOL, quote)).toContain("Phoenix doesn't show");
  expect(moveBlock(order({ terms: { postOnly: true } }), { price: 200 }, SOL, quote)).toContain("post-only");
  expect(moveBlock(order(), { price: 190.005 }, SOL, quote)).toContain("multiple of 0.01");
  expect(moveBlock(order(), { size: 0.15 }, SOL, quote)).toContain("multiple of 0.1");
  expect(moveBlock(order(), { size: 0 }, SOL, quote)).not.toBeNull();
});

test("a moved stop keeps the gap to its limit, and never lands where it triggers at once", () => {
  expect(replacementOrder(stop({ price: 211 }), { price: 215 }, SOL).kind).toEqual({ type: "stop", triggerPrice: "215", limitPrice: "216" });
  expect(replacementOrder(stop(), { price: 215 }, SOL).kind).toEqual({ type: "stop", triggerPrice: "215", limitPrice: null });
  expect(moveBlock(stop(), { price: 199 }, SOL, quote)).toBe("The stop would trigger at once");
});

test("a normal move doesn't ask; a far price, a stop and an order grown large do", () => {
  const guard = { quote, available: 1000, leverage: 1, settings: { largeOrderPct: 25, confirmActions: true } };
  expect(moveNote(order(), { price: 194 }, guard)).toBeNull();
  expect(moveNote(order(), { size: 1 }, guard)).toBeNull();
  expect(moveNote(order(), { price: 19.4 }, guard)).toContain("below the market");
  expect(moveNote(order(), { size: 4 }, guard)).toContain("78% of your available");
  expect(moveNote(stop(), { price: 215 }, guard)).toContain("stop");
  // asking turned off: only the slips still ask
  const quiet = { ...guard, settings: { ...guard.settings, confirmActions: false } };
  expect(moveNote(stop(), { price: 215 }, quiet)).toBeNull();
  expect(moveNote(stop(), { price: 2150 }, quiet)).toContain("above the market");
});

test("only what was typed over changes", () => {
  const shown = { price: "195", size: "2" };
  expect(typedChange(shown, shown)).toBeNull();
  expect(typedChange({ price: "194", size: "2" }, shown)).toEqual({ price: 194, size: undefined });
});

test("one step: the venue gets the old order, what was left, and the new one", async () => {
  answer = async () => ({ result: { clientId: "c", venueOrderId: "o2", status: "open", filledSize: 0, avgPrice: null, txSignature: null, message: null, latencyMs: null } }) as MoveOutcome;
  expect(await moveOrder(order(), { price: 190 }, SOL)).toBe(true);
  expect(sent).toHaveLength(1);
  expect(sent[0]).toMatchObject({ old: "o1", left: 2, req: { kind: { price: "190" } } });
  expect(lastToast().text).toBe("Moved limit buy 2 SOL to 190.00");
});

test("a failed replacement says the old order is gone; an unknown one is sent once", async () => {
  answer = async () => ({ error: { kind: "rejected", message: "no margin" } });
  expect(await moveOrder(order(), { price: 190 }, SOL)).toBe(true);
  expect(lastToast()).toMatchObject({ type: "error" });
  expect(lastToast().text).toContain("the old order is gone and no new one was placed. no margin");

  sent = [];
  answer = async () => ({ error: { kind: "unknown", message: "timeout" } });
  await moveOrder(order(), { price: 190 }, SOL);
  expect(sent).toHaveLength(1);
  expect(lastToast().text).toContain("isn't confirmed. Check open orders");

  answer = () => Promise.reject({ kind: "rejected", message: "busy" });
  expect(await moveOrder(order(), { price: 190 }, SOL)).toBe(false);
  expect(lastToast().text).toContain("The old order wasn't changed");
});

test("an order already on the move isn't sent again", async () => {
  let done = (_: MoveOutcome) => {};
  answer = () => new Promise((resolve) => (done = resolve));
  const first = moveOrder(order(), { price: 190 }, SOL);
  expect(await moveOrder(order(), { price: 191 }, SOL)).toBe(false);
  while (sent.length === 0) await new Promise((r) => setTimeout(r, 0));
  done({ error: { kind: "rejected", message: "x" } } as MoveOutcome);
  await first;
  expect(sent).toHaveLength(1);
});
