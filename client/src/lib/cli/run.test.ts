import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { toast } from "sonner";
import { MARKETS } from "@/mock/catalog";
import type { OrderRequest, Position } from "@/model";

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
const { useMarket } = await import("@/store/market");
const { useSession } = await import("@/store/session");
const { useFlights } = await import("@/store/flights");
const { runCli } = await import("./run");

const SOL = { symbol: "SOL", venue: "pacifica" as const };
let sent: OrderRequest[] = [];
let asked: string[] = [];
const run = (line: string, answer = true) => runCli(line, { market: SOL, confirm: async (prompt) => (asked.push(prompt), answer) });

let original: typeof sources.source.placeOrder;
beforeAll(async () => {
  await sources.initSource("mock");
  await sources.source.walletCreate("test password 123", true).catch(() => {});
  useAccount.setState({ wallet: await sources.source.walletStatus() });
  original = sources.source.placeOrder;
  sources.source.placeOrder = async (_venue, order) => {
    sent.push(order);
    return { clientId: order.clientId, venueOrderId: "1", status: "open", filledSize: 0, avgPrice: null, txSignature: null, message: null, latencyMs: 1 };
  };
});
afterAll(() => void (sources.source.placeOrder = original));
beforeEach(async () => {
  [sent, asked] = [[], []];
  useSession.setState({ isUnlocked: true });
  const now = Date.now();
  useMarket.setState((s) => ({
    markets: MARKETS,
    feeds: { ...s.feeds, pacifica: { status: "live", updatedAt: now } },
    books: { "pacifica:SOL": { bids: [{ price: 149.9, size: 100, venue: "pacifica" }], asks: [{ price: 150, size: 100, venue: "pacifica" }], updatedAt: now } },
  }));
  const desk = await sources.source.desk();
  useAccount.setState({ desk: { ...desk, venues: desk.venues.map((v) => (v.venue === "pacifica" ? { ...v, availableUsd: 1000, positions: [] } : v)) } });
});
const hold = (margin: number) =>
  useAccount.setState((s) => ({ desk: { ...s.desk!, venues: s.desk!.venues.map((v) => (v.venue === "pacifica" ? { ...v, positions: [{ kind: "perp", venue: "pacifica", symbol: "SOL", side: "long", size: 10, mark: 150, margin } as Position] } : v)) } }));

test("a limit far through the market is confirmed first, and a no sends nothing", async () => {
  expect(await run("buy 0.1 1500", false)).toEqual({ ok: false, text: "Cancelled" });
  expect(asked).toEqual(["Check the price. Price is 900.0% above the market. Long 0.1 SOL @ 1,500.00 on Pacifica"]);
  expect(sent).toEqual([]);
  await run("buy 0.1 149");
  expect(asked).toHaveLength(1);
  expect(sent).toHaveLength(1);
});

test("a scale with one end typed wrong is confirmed too", async () => {
  await run("scale buy 10 149 14.9 5", false);
  expect(asked[0]).toContain("Check the price. Price is 90.1% below the market");
});

test("a USD size goes out as described: whole lots, rounded down", async () => {
  const out = await run("buy $100");
  expect(sent[0].size).toEqual({ unit: "base", value: "0.66" });
  expect(out.text).toContain("Long 0.66 SOL");
});

test("below the dollar minimum, off the lot or off the tick never leaves", async () => {
  expect((await run("buy 0.05")).text).toBe("Minimum 0.07 SOL ($10.50)");
  expect((await run("buy $1")).text).toBe("Minimum 0.07 SOL ($10.50)");
  expect((await run("buy 0.105")).text).toBe("Size must be a multiple of 0.01");
  expect((await run("buy 1 149.005")).text).toBe("Price must be a multiple of 0.01");
  expect(sent).toEqual([]);
});

test("the large-order guard uses the leverage the account holds the market at, else the venue's setting, 1x when unknown", async () => {
  const read = sources.source.leverage;
  sources.source.leverage = async () => null;
  // $750 of $1,000 available
  await run("buy 5", false);
  expect(asked[0]).toStartWith("Large order: 75% of available");
  hold(150); // $1,500 on $150 margin: 10x, so the same order takes 7.5%
  await run("buy 5");
  expect(asked).toHaveLength(1);
  expect(sent).toHaveLength(1);
  // nothing held, but the venue says 10x
  hold(0);
  useAccount.setState((s) => ({ desk: { ...s.desk!, venues: s.desk!.venues.map((v) => ({ ...v, positions: [] })) } }));
  sources.source.leverage = async () => 10;
  await run("buy 5");
  sources.source.leverage = read;
  expect(asked).toHaveLength(1);
  expect(sent).toHaveLength(2);
});

test("bid and ask rest post-only at the best price; without a live book nothing goes out", async () => {
  await run("bid 1");
  await run("ask 1");
  expect(sent.map((o) => [o.side, o.kind])).toEqual([
    ["buy", { type: "limit", price: "149.9", tif: "post_only" }],
    ["sell", { type: "limit", price: "150", tif: "post_only" }],
  ]);
  useMarket.setState((s) => ({ books: { "pacifica:SOL": { ...s.books["pacifica:SOL"], updatedAt: Date.now() - 60_000 } } }));
  expect((await run("bid 1")).text).toContain("Waiting for a live");
  expect(sent).toHaveLength(2);
});

test("breakeven refuses, with the reason, when the stop would trigger at once", async () => {
  hold(150);
  const entry = (px: number) => useAccount.setState((s) => ({ desk: { ...s.desk!, venues: s.desk!.venues.map((v) => ({ ...v, positions: v.positions.map((p) => ({ ...p, entry: px })) })) } }));
  useMarket.setState({ tickers: {} });
  const set = sources.source.setPositionTpsl;
  const stops: unknown[] = [];
  sources.source.setPositionTpsl = async (...args) => void stops.push(args);
  entry(151);
  expect((await run("breakeven")).text).toContain("would trigger at once");
  expect(stops).toEqual([]);
  entry(140);
  expect((await run("breakeven")).ok).toBe(true);
  sources.source.setPositionTpsl = set;
  expect(stops).toEqual([["pacifica", "SOL", "long", undefined, { triggerPrice: "140", limitPrice: null }, "cli"]]);
});

const wallet = (pubkey: string) => useAccount.setState((s) => ({ wallet: { ...s.wallet, pubkey } }));

test("an unconfirmed order can only be checked by the wallet that sent it, and locks only that wallet", async () => {
  const [send, status, own] = [sources.source.placeOrder, sources.source.orderStatus, useAccount.getState().wallet.pubkey!];
  let checks = 0;
  sources.source.placeOrder = () => Promise.reject({ kind: "unknown", message: "timeout" });
  sources.source.orderStatus = async () => (checks++, null);
  const check = async () => {
    const held = toast.getToasts().findLast((t) => "title" in t && String(t.title).includes("not confirmed")) as unknown as { action: { onClick: (e: unknown) => void } };
    held.action.onClick({ preventDefault() {} });
    await new Promise((r) => setTimeout(r, 5));
  };
  try {
    expect((await run("buy 1")).ok).toBe(false);
    sources.source.placeOrder = send;
    expect((await run("buy 1")).text).toContain("isn't confirmed yet");

    // the other wallet's account has no such order: "not found" there would free the lock and invite a second send
    wallet("walletB");
    await check();
    expect(checks).toBe(0);
    expect((await run("buy 1")).ok).toBe(true);

    wallet(own);
    expect((await run("buy 1")).text).toContain("isn't confirmed yet");
    await check();
    expect(checks).toBe(1);
    expect((await run("buy 1")).ok).toBe(true);
  } finally {
    [sources.source.placeOrder, sources.source.orderStatus] = [send, status];
    wallet(own);
    useFlights.setState({ locks: {} });
  }
});

test("a prompt answered after a wallet switch sends nothing", async () => {
  const own = useAccount.getState().wallet.pubkey!;
  const out = await runCli("buy 1 1500", { market: SOL, confirm: async () => (wallet("walletB"), true) });
  wallet(own);
  expect(out).toEqual({ ok: false, text: "The wallet changed. Nothing was sent." });
  expect(sent).toEqual([]);
});
