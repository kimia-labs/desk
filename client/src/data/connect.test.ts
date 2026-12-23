import { expect, test } from "bun:test";
import type { StreamEvent, Trade } from "@/model";
import { TRADES_KEPT, marketById, useMarket } from "@/store/market";
import { createEventQueue, enqueue, loadSpot, startData, streamStalled } from "./connect";
import { FARTCOIN } from "./mockCg/tokens";
import { initSource } from "./source";

const ticker = (marketId: string, last: number) => ({ type: "ticker", data: { marketId, last } }) as unknown as StreamEvent;
const trades = (marketId: string, prices: number[]) =>
  ({ type: "trades", data: { marketId, trades: prices.map((price) => ({ price }) as unknown as Trade) } }) as StreamEvent;
const status = { type: "status", data: { venue: "phoenix", status: "disconnected" } } as StreamEvent;

test("ticker updates are latest-wins per market and keep causal order", () => {
  const q = createEventQueue();
  q.push(ticker("phoenix:SOL", 1));
  q.push(status);
  q.push(ticker("phoenix:BTC", 9));
  q.push(ticker("phoenix:SOL", 2));
  expect(q.drain()).toEqual([status, ticker("phoenix:BTC", 9), ticker("phoenix:SOL", 2)]);
  expect(q.drain()).toEqual([]);
});

test("queue stays bounded however many updates arrive before a flush", () => {
  const q = createEventQueue();
  for (let i = 0; i < 10_000; i++) {
    q.push(ticker(`phoenix:M${i % 5}`, i));
    q.push(trades(`phoenix:M${i % 5}`, [i]));
  }
  expect(q.size).toBe(10);
});

test("trades merge per market, oldest first, capped", () => {
  const q = createEventQueue();
  q.push(trades("phoenix:SOL", [1, 2]));
  q.push(trades("phoenix:SOL", [3]));
  const [merged] = q.drain();
  expect(merged.type === "trades" && merged.data.trades.map((t) => t.price)).toEqual([1, 2, 3]);
  for (let i = 0; i < TRADES_KEPT + 10; i++) q.push(trades("phoenix:SOL", [i]));
  const [capped] = q.drain();
  expect(capped.type === "trades" && capped.data.trades.length).toBe(TRADES_KEPT);
  expect(capped.type === "trades" && capped.data.trades.at(-1)?.price).toBe(TRADES_KEPT + 9);
});

test("watchdog fires only when data is expected and the stream is silent", () => {
  expect(streamStalled(20_000, 0, true)).toBe(true);
  expect(streamStalled(10_000, 0, true)).toBe(false);
  expect(streamStalled(60_000, 0, false)).toBe(false);
});

test("pool stats are latest-wins per pool; launches dedupe per mint and kind", () => {
  const q = createEventQueue();
  const stats = (pool: string, at: number) => ({ type: "pool_stats", data: { pool, windows: [], at } }) as StreamEvent;
  const launch = (mint: string, kind: string) => ({ type: "launch", data: { kind, mint, at: 1 } }) as StreamEvent;
  q.push(stats("P1", 1));
  q.push(launch("M1", "launchpad_new"));
  q.push(stats("P1", 2));
  q.push(launch("M1", "launchpad_new"));
  q.push(launch("M1", "launchpad_graduated"));
  expect(q.drain()).toEqual([stats("P1", 2), launch("M1", "launchpad_new"), launch("M1", "launchpad_graduated")]);
});

test("loadSpot lists the token once, however many widgets ask", async () => {
  await initSource("mock");
  const [a, b] = await Promise.all([loadSpot(FARTCOIN), loadSpot(FARTCOIN)]);
  expect(a).toBe(b);
  expect(a.kind).toBe("spot");
  expect(marketById(`solana:${FARTCOIN}`)).toBe(a);
});

test("a flush leaves the maps it has no events for untouched", async () => {
  const flushed = () => new Promise((r) => setTimeout(r, 80));
  const before = useMarket.getState();
  enqueue(ticker("phoenix:SOL", 5));
  await flushed();
  const after = useMarket.getState();
  expect(after.tickers["phoenix:SOL"].last).toBe(5);
  expect(after.trades).toBe(before.trades);
  expect(after.books).toBe(before.books);
  enqueue(trades("phoenix:SOL", [7]));
  await flushed();
  expect(useMarket.getState().trades["phoenix:SOL"][0].price).toBe(7);
  expect(useMarket.getState().tickers).toBe(after.tickers);
  expect(useMarket.getState().liquidations).toBe(before.liquidations);
});

test("the startup snapshot keeps the solana feed and opened tokens", async () => {
  await initSource("mock");
  await loadSpot(FARTCOIN);
  const stop = await startData("mock");
  while (!useMarket.getState().ready) await new Promise((r) => setTimeout(r, 20));
  stop();
  expect(useMarket.getState().feeds.solana.status).toBe("live");
  expect(marketById(`solana:${FARTCOIN}`)).toBeDefined();
});
