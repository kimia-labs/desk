import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import type { Route } from "@/lib/bestVenue";
import { MARKETS } from "@/mock/catalog";
import type { Market } from "@/model";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const sources = await import("@/data/source");
const { compareVenues } = await import("@/lib/bestVenue");
const { useAccount } = await import("@/store/account");
const { useJournal } = await import("@/store/journal");
const { useMarket } = await import("@/store/market");
const { sendRoute } = await import("./send");
const { readVenues } = await import("./useVenues");

const PEERS = MARKETS.filter((m) => m.symbol === "SOL" && (m.venue === "pacifica" || m.venue === "phoenix"));
const at = () => Date.now();
const lvl = (m: Market, price: number, size: number) => ({ price, size, venue: m.venue });

beforeAll(async () => {
  await sources.initSource("mock");
  await sources.source.walletCreate("test password 123", true).catch(() => {});
});
afterAll(() => sources.source.dev!.forceOrder("none"));

beforeEach(async () => {
  sources.source.dev!.forceOrder("none");
  const live = { status: "live" as const, updatedAt: at() };
  useMarket.setState((s) => ({
    markets: MARKETS,
    feeds: { ...s.feeds, pacifica: live, phoenix: live },
    books: Object.fromEntries(PEERS.map((m) => [m.id, { bids: [lvl(m, 196, 100)], asks: [lvl(m, 196.1, 1), lvl(m, 196.8, 100)], updatedAt: at() }])),
    tickers: Object.fromEntries(PEERS.map((m) => [m.id, { marketId: m.id, last: 196, mark: 196.05, change24h: 0, fundingLong: 0, updatedAt: at() }])),
  }));
  useAccount.setState({ desk: await sources.source.desk() });
  useJournal.setState({ entries: [] });
});

const split = (): Route => compareVenues(readVenues(PEERS), PEERS[0], { side: "long", size: 2, leverage: 5, reduceOnly: false }, at()).split!;

test("both legs go out once and land in the journal with their pre-trade mid", async () => {
  const sent = await sendRoute(split());
  expect(sent.map((s) => "answer" in s.outcome && s.outcome.answer.filledSize)).toEqual([1, 1]);
  const { entries } = useJournal.getState();
  expect(entries.map((e) => e.venue).sort()).toEqual(["pacifica", "phoenix"]);
  expect(entries.every((e) => Math.abs(e.preMid! - 196.05) < 1e-6)).toBe(true);
  expect(new Set(sent.map((s) => s.order.clientId)).size).toBe(2);
});

test("one leg fails: the other is kept, nothing is sent twice", async () => {
  sources.source.dev!.forceOrder("every_other_rejected");
  const sent = await sendRoute(split());
  expect(sent.map((s) => ("error" in s.outcome ? s.outcome.error.kind : "filled")).sort()).toEqual(["filled", "rejected"]);
  expect(useJournal.getState().entries).toHaveLength(1);
});

test("unconfirmed legs keep the clientId the venue is asked about", async () => {
  sources.source.dev!.forceOrder("unknown");
  const sent = await sendRoute(split());
  expect(sent.every((s) => "error" in s.outcome && s.outcome.error.kind === "unknown")).toBe(true);
  await expect(sources.source.orderStatus("pacifica", sent[0].order.clientId)).rejects.toMatchObject({ kind: "unknown" });
});

test("a venue gone stale since the click: neither leg goes", async () => {
  const route = split();
  useMarket.setState((s) => ({ books: { ...s.books, "phoenix:SOL": { ...s.books["phoenix:SOL"], updatedAt: at() - 11_000 } } }));
  const sent = await sendRoute(route);
  expect(sent.map((s) => "notSent" in s.outcome && s.outcome.notSent)).toEqual(["the other order can't go", "Prices out of date"]);
  expect(useJournal.getState().entries).toHaveLength(0);
});

test("approval per order: refusing the second leaves the first, a failed first stops the second", async () => {
  let asked = 0;
  const second = await sendRoute(split(), async () => ++asked === 1);
  expect(second.map((s) => ("answer" in s.outcome ? "filled" : "notSent" in s.outcome && s.outcome.notSent))).toEqual(["filled", "cancelled"]);
  sources.source.dev!.forceOrder("rejected");
  asked = 0;
  const stopped = await sendRoute(split(), async () => ++asked > 0);
  expect(asked).toBe(1);
  expect(stopped.map((s) => ("error" in s.outcome ? s.outcome.error.kind : "notSent" in s.outcome && s.outcome.notSent))).toEqual(["rejected", "Pacifica didn't fill"]);
});

test("TP / SL goes on every leg at its own venue", async () => {
  const input = { side: "long" as const, size: 2, leverage: 5, reduceOnly: false, takeProfit: { trigger: 210 }, stopLoss: { trigger: 180 } };
  const sent = await sendRoute(compareVenues(readVenues(PEERS), PEERS[0], input, at()).split!);
  for (const { order } of sent) {
    expect(order.takeProfit?.triggerPrice).toBe("210");
    expect(order.stopLoss?.triggerPrice).toBe("180");
  }
});

test("only a picked leverage is sent, never to Phoenix or with reduce-only", async () => {
  const route = split();
  const leverages = async (input: Partial<Route["input"]>) =>
    Object.fromEntries((await sendRoute({ ...route, input: { ...route.input, ...input } })).map((s) => [s.outcome.leg.market.venue, s.order.leverage]));
  expect(await leverages({})).toEqual({ pacifica: undefined, phoenix: undefined });
  expect(await leverages({ setLeverage: 4 })).toEqual({ pacifica: 4, phoenix: undefined });
  expect(await leverages({ setLeverage: 4, reduceOnly: true })).toEqual({ pacifica: undefined, phoenix: undefined });
});
