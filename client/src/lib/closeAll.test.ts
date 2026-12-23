import { afterAll, beforeAll, expect, test } from "bun:test";
import type { PanicAsk } from "@/gen";
import type { DataSource } from "@/data/source";
import type { OrderRequest, Position, Venue } from "@/model";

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
const { cancelAllOrders } = await import("./tradeActions");
const { mockPanic } = await import("@/data/mockPanic");
const { answerPanicAsks } = await import("@/shell/PanicMenu");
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

test("every-trade mode: cancel all asks once per venue", async () => {
  const venues: Venue[] = [];
  data.source.confirmSensitive = async () => {};
  data.source.cancelAll = async (venue) => (venues.push(venue), 2);
  const done = answerDialogs();
  expect(await cancelAllOrders(["pacifica", "phoenix"])).toBe(4);
  expect(done()).toBe(2);
  expect(venues).toEqual(["pacifica", "phoenix"]);
});

const ask = (id: string, orders: PanicAsk["orders"] = null): PanicAsk => ({ id, reason: "Close 1 positions", orders });
const order: OrderRequest = { clientId: "c1", symbol: "SOL", side: "sell", kind: { type: "market", slippageBps: 300 }, size: { unit: "base", value: "2" }, reduceOnly: true };

/** Rust's side of the question: `put` asks, `answers` is what it heard. */
function rustAsks() {
  let put: (ask: PanicAsk) => void = () => {};
  const answers: [string, boolean][] = [];
  data.source.onPanicAsk = (cb) => ((put = cb), () => {});
  data.source.panicAnswer = async (id, ok) => void answers.push([id, ok]);
  answerPanicAsks();
  return { put: (a: PanicAsk) => put(a), answers };
}

test("a Panic's question opens the password dialog once, for exactly Rust's orders", async () => {
  const approved: [Venue, OrderRequest][] = [];
  data.source.securityGet = async () => ({ mode: "every_trade" });
  data.source.confirmOrders = async (orders) => void approved.push(...orders);
  const { put, answers } = rustAsks();
  const done = answerDialogs();
  const question = ask("a1", [["pacifica", order]]);
  put(question);
  put(question); // Rust repeats it until it hears back
  await Bun.sleep(20);
  expect(done()).toBe(1);
  expect(approved).toEqual([["pacifica", order]]);
  expect(answers).toEqual([["a1", true]]);

  put(ask("a2"));
  await Bun.sleep(20);
  useSensitive.getState().request?.finish(false);
  await Bun.sleep(5);
  expect(answers[1]).toEqual(["a2", false]);
});

test("the mock's Panic sends nothing while locked; close takes perps only, flatten the rest", async () => {
  const at = (kind: Position["kind"], symbol: string, claimable?: boolean) => ({ venue: "pacifica", kind, symbol, side: kind === "perp" ? "short" : "yes", size: 2, claimable }) as Position;
  let positions = [at("perp", "SOL"), at("prediction", "m1"), at("prediction", "won", true)];
  let isUnlocked = false;
  const sent: OrderRequest[] = [];
  const fake = {
    sessionStatus: async () => ({ unlocked: isUnlocked }),
    account: async (venue: Venue) => ({ openOrders: [], positions: venue === "pacifica" ? positions : [] }),
    placeOrder: async (_: Venue, o: OrderRequest) => {
      sent.push(o);
      positions = positions.filter((p) => p.symbol !== o.symbol);
    },
    pairs: async () => [],
  } as unknown as DataSource;
  const api = mockPanic(() => fake, { byItself: async () => {}, algos: () => {} }, () => {});
  api.onPanicAsk((a) => void api.panicAnswer(a.id, isUnlocked));
  expect(await api.panic("flatten")).toMatchObject({ refused: true });
  expect(sent).toEqual([]);
  isUnlocked = true;
  expect(await api.panic("close")).toEqual({ done: ["2 SOL short on Pacifica"], left: [], refused: false });
  expect(sent[0]).toMatchObject({ side: "buy", reduceOnly: true });
  await api.panic("flatten");
  expect(sent.map((o) => o.symbol)).toEqual(["SOL", "m1"]);
});
