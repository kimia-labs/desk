import { afterAll, beforeAll, expect, test } from "bun:test";
import type { OpenOrder, OrderRequest, OrderResult, Position, SentOrder, Venue, VenueAccount } from "@/model";

const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
// a namespace: `source` is only set by initSource
const data = await import("@/data/source");
const { useAccount } = await import("@/store/account");
const { useJournal } = await import("@/store/journal");
const { useSession } = await import("@/store/session");
const { useSensitive } = await import("./sensitive");
const { usePairs } = await import("@/store/pairs");
const { useStrategyRuns } = await import("@/store/strategyRuns");
const { cancelAllOrders, closeAllPositions } = await import("./tradeActions");
const { flattenEverything } = await import("./flatten");
const { runPanic } = await import("@/shell/PanicMenu");

const position = (venue: Venue, symbol: string): Position => ({ venue, kind: "perp", symbol, side: "long", size: 2, entry: 1, mark: 1, uPnl: 0, margin: 1, equityUsd: 1 });

let restore: () => void;
beforeAll(async () => {
  await data.initSource("mock");
  // test files share these modules
  const [source, original] = [data.source, { ...data.source }];
  const [account, session, journal] = [useAccount.getState(), useSession.getState(), useJournal.getState()];
  restore = () => {
    Object.assign(source, original);
    useAccount.setState(account, true);
    useSession.setState(session, true);
    useJournal.setState(journal, true);
  };
  useAccount.setState({ wallet: { ...useAccount.getState().wallet, kind: "key", touchId: false, storage: "file" } });
  useSession.setState({ mode: { mode: "every_trade" } });
});

afterAll(() => restore());

/** Types the password into each confirm dialog as it opens; returns how many opened. */
function answerDialogs() {
  let count = 0;
  const off = useSensitive.subscribe(({ request }, before) => {
    if (!request || request.id === before.request?.id) return;
    count++;
    void request.run("pw").then(() => request.finish(true));
  });
  return () => (off(), count);
}

test("every-trade mode: one password covers exactly the orders Close all sends", async () => {
  const approved: [Venue, OrderRequest][] = [];
  const sent: [Venue, OrderRequest][] = [];
  data.source.confirmOrders = async (orders) => void approved.push(...orders);
  data.source.placeOrder = async (venue, req) => {
    sent.push([venue, req]);
    return { clientId: req.clientId, venueOrderId: "1", status: "filled", filledSize: 2, avgPrice: 1, txSignature: null, message: null, latencyMs: 1 };
  };
  const done = answerDialogs();
  expect(await closeAllPositions([position("pacifica", "SOL"), position("phoenix", "ETH"), position("phoenix", "BTC")])).toBe(3);
  expect(done()).toBe(1);
  expect(sent).toHaveLength(3);
  expect(sent).toEqual(approved);
});

test("every-trade mode: cancel all asks once per venue", async () => {
  const venues: Venue[] = [];
  data.source.confirmSensitive = async () => {};
  data.source.cancelAll = async (venue) => (venues.push(venue), 2);
  const done = answerDialogs();
  expect(await cancelAllOrders(["pacifica", "phoenix"])).toBe(4);
  expect(done()).toBe(2);
  expect(venues).toEqual(["pacifica", "phoenix"]);
});

// ---- closing whole, one unlock for all ----

const answer = (req: OrderRequest, status: OrderResult["status"], filledSize: number): SentOrder => ({ clientId: req.clientId, venueOrderId: "1", status, filledSize, avgPrice: 1, txSignature: null, message: null, latencyMs: 1 });
const account = (venue: Venue, positions: Position[], openOrders: OpenOrder[] = []): VenueAccount => ({ venue, status: "ok", equityUsd: 0, uPnl: 0, positions, openOrders });
const sizeOf = (req: OrderRequest) => Number(req.size.value);
const unlocked = () => useSession.setState({ mode: { mode: "session", minutes: null }, isUnlocked: true });

test("close all: a part fill is not closed; the rest is sent again, never more than is left", async () => {
  unlocked();
  const sent: number[] = [];
  // the venue's account lags: it still shows the whole position
  data.source.account = async (venue) => account(venue, [position("pacifica", "SOL")]);
  data.source.placeOrder = async (_, req) => (sent.push(sizeOf(req)), sent.length === 1 ? answer(req, "partially_filled", 1.5) : answer(req, "filled", 0.5));
  expect(await closeAllPositions([position("pacifica", "SOL")])).toBe(1);
  expect(sent).toEqual([2, 0.5]);
});

test("close all: gives up after three tries and does not count it", async () => {
  unlocked();
  const sent: OrderRequest[] = [];
  data.source.account = async (venue) => account(venue, [position("pacifica", "SOL")]);
  data.source.placeOrder = async (_, req) => {
    sent.push(req);
    throw { kind: "rejected", message: "price moved" };
  };
  expect(await closeAllPositions([position("pacifica", "SOL")])).toBe(0);
  expect(sent).toHaveLength(3);
  expect(new Set(sent.map((o) => o.clientId)).size).toBe(3);
  expect(sent.every((o) => o.reduceOnly)).toBe(true);
});

test("close all: an unknown result is never sent again", async () => {
  unlocked();
  let sent = 0;
  data.source.placeOrder = async () => {
    sent++;
    throw { kind: "unknown", message: "timeout" };
  };
  expect(await closeAllPositions([position("pacifica", "SOL")])).toBe(0);
  expect(sent).toBe(1);

  // accepted, and the venue then can't say
  data.source.placeOrder = async (_, req) => (sent++, answer(req, "pending", 0));
  data.source.orderStatus = async () => {
    throw { kind: "unknown", message: "still waiting" };
  };
  expect(await closeAllPositions([position("pacifica", "SOL")])).toBe(0);
  expect(sent).toBe(2);
});

test("flatten: cancels, closes and sells per venue; a dead venue stops no other and is named", async () => {
  unlocked();
  const no = { ...position("jupiter_predict", "m1"), kind: "prediction", side: "no" } as Position;
  const won = { ...no, symbol: "m2", claimable: true } as Position;
  const order = { venue: "pacifica", symbol: "ETH", side: "buy", size: 1, price: 1, status: "open", orderType: "limit", venueOrderId: "9" } as OpenOrder;
  const held: Partial<Record<Venue, Position[]>> = { pacifica: [position("pacifica", "SOL")], jupiter_predict: [no, won] };
  let orders = [order];
  const calls: string[] = [];
  useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [account("phoenix", [position("phoenix", "BTC")]), account("pacifica", []), account("jupiter_predict", [])] } });
  data.source.account = async (venue) => {
    if (venue === "phoenix") throw { kind: "network", message: "down" };
    return account(venue, held[venue] ?? [], venue === "pacifica" ? orders : []);
  };
  data.source.cancelAll = async (venue) => (calls.push(`cancel ${venue}`), (orders = []), 1);
  data.source.placeOrder = async (venue, req) => {
    calls.push(`${req.side} ${req.symbol}`);
    if (venue === "phoenix") throw { kind: "network", message: "down" };
    held[venue] = held[venue]!.filter((p) => p.symbol !== req.symbol);
    return answer(req, "filled", 2);
  };
  data.source.pairs = async () => [];
  const left = await flattenEverything();
  expect(calls.filter((c) => c !== "sell BTC").sort()).toEqual(["cancel pacifica", "sell SOL", "sell m1"]);
  expect(calls.indexOf("cancel pacifica")).toBeLessThan(calls.indexOf("sell SOL"));
  expect(left).toEqual(["Phoenix can't be read, check it yourself"]);
}, 15_000);

test("panic: strategies and algos end before anything is closed", async () => {
  unlocked();
  const calls: string[] = [];
  useStrategyRuns.setState({ runs: [] });
  usePairs.setState({ pairs: [] });
  useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [account("pacifica", [position("pacifica", "SOL")])] } });
  data.source.strategyStopLive = async () => (calls.push("strategies"), 0);
  data.source.algoStopAll = async () => {
    await new Promise((r) => setTimeout(r, 20));
    calls.push("algos");
    return [];
  };
  data.source.placeOrder = async (_, req) => (calls.push("close"), answer(req, "filled", 2));
  await runPanic("close");
  expect(calls).toEqual(["strategies", "algos", "close"]);
});

const twap = { venue: "hyperliquid", id: "7", symbol: "SOL", side: "buy", size: 2, filled: 1, minutes: 60, reduceOnly: false, startedAt: 0 } as const;
const withTwap = () => useAccount.setState({ desk: { totalEquityUsd: 0, uPnl: 0, venues: [{ ...account("hyperliquid", [position("hyperliquid", "SOL")]), twaps: [twap] }] } });

test("panic: a TWAP the venue runs ends before the close, and is cancelled once", async () => {
  unlocked();
  withTwap();
  const calls: string[] = [];
  data.source.algoStopAll = async () => [];
  data.source.venueTwapCancel = async (_, symbol, id) => void calls.push(`twap ${symbol} ${id}`);
  data.source.placeOrder = async (_, req) => (calls.push("close"), answer(req, "filled", 2));
  await runPanic("close");
  expect(calls).toEqual(["twap SOL 7", "close"]);
});

test("panic: cancel all reaches a venue that only has a TWAP", async () => {
  unlocked();
  withTwap();
  const venues: Venue[] = [];
  data.source.algoStopAll = async () => [];
  data.source.cancelAll = async (venue) => (venues.push(venue), 1);
  await runPanic("cancel");
  expect(venues).toEqual(["hyperliquid"]);
});

test("flatten: a TWAP that would not stop is named", async () => {
  unlocked();
  withTwap();
  let cancels = 0;
  data.source.account = async (venue) => ({ ...account(venue, []), twaps: [twap] });
  data.source.cancelAll = async () => (cancels++, 0);
  expect((await flattenEverything()).join()).toContain("TWAP Buy 2.00 SOL");
  expect(cancels).toBeGreaterThan(0);
}, 30_000);
