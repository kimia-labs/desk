import { beforeAll, expect, test } from "bun:test";
import type { OrderRequest } from "@/model";
import { mockSource as mock } from "./mock";

const order = (symbol: string, extra: Partial<OrderRequest> = {}): OrderRequest => ({
  clientId: crypto.randomUUID(), symbol, side: "buy", kind: { type: "market", slippageBps: 50 }, size: { unit: "base", value: "1" }, reduceOnly: false, ...extra,
});
const account = () => mock.account("hyperliquid");

beforeAll(async () => {
  globalThis.localStorage ??= { getItem: () => null, setItem() {} } as unknown as Storage;
  await mock.walletCreate("test password 123", true).catch(() => {});
  await mock.hyperliquidLink(`0x${"1".repeat(64)}`).catch(() => {});
});

test("a spot buy moves coins and opens no position", async () => {
  const before = await account();
  await mock.placeOrder("hyperliquid", order("@107"));
  const after = await account();
  expect(after.positions).toEqual(before.positions);
  const hype = (a: typeof after) => a.balances!.find((b) => b.token === "HYPE")!.total;
  expect(hype(after) - hype(before)).toBeCloseTo(1, 2);
  expect(await mock.marginMode("hyperliquid", "@107")).toBeNull();
  await expect(mock.placeOrder("hyperliquid", order("@107", { reduceOnly: true, side: "sell" }))).rejects.toMatchObject({ kind: "rejected" });
});

test("an isolated position keeps its own margin, which can be moved", async () => {
  await mock.setMarginMode("hyperliquid", "SOL", "isolated");
  await mock.placeOrder("hyperliquid", order("SOL", { leverage: 5 }));
  const held = async () => (await account()).positions.find((p) => p.symbol === "SOL")!;
  const first = await held();
  expect(first.marginMode).toBe("isolated");
  expect(first.liqPx).toBeGreaterThan(0);
  await expect(mock.setMarginMode("hyperliquid", "SOL", "cross")).rejects.toMatchObject({ code: "open_position" });
  await mock.moveMargin("hyperliquid", "SOL", "long", "20");
  const more = await held();
  expect(more.margin - first.margin).toBeCloseTo(20, 6);
  expect(more.liqPx!).toBeLessThan(first.liqPx!);
});

test("a builder market trades on its own balance", async () => {
  const before = await account();
  await mock.placeOrder("hyperliquid", order("xyz:TSLA", { leverage: 10 }));
  const after = await account();
  expect(after.availableUsd).toBe(before.availableUsd!);
  expect(after.pools![0].availableUsd).toBeLessThan(before.pools![0].availableUsd);
});

test("cancel all takes the venue's TWAPs too", async () => {
  await mock.venueTwapStart("hyperliquid", { symbol: "BTC", side: "buy", size: "0.01", minutes: 30, reduceOnly: false, randomize: false });
  expect((await account()).twaps).toHaveLength(1);
  expect(await mock.cancelAll("hyperliquid")).toBe(1);
  expect((await account()).twaps).toHaveLength(0);
});
