import { expect, test } from "bun:test";
import type { StreamEvent, Trade } from "@/model";
import { TRADES_KEPT } from "@/store/market";
import { createEventQueue, streamStalled } from "./connect";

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
