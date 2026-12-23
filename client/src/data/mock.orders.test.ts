import { beforeAll, expect, test } from "bun:test";
import type { OrderRequest } from "@/model";
import { mockSource as mock } from "./mock";

const order = (extra: Partial<OrderRequest>): OrderRequest => ({
  clientId: crypto.randomUUID(), symbol: "SOL", side: "buy", kind: { type: "market", slippageBps: 50 }, size: { unit: "base", value: "1" }, reduceOnly: false, ...extra,
});
const orders = async () => (await mock.account("pacifica")).openOrders.filter((o) => o.symbol === "SOL");

beforeAll(() => mock.walletCreate("test password 123", true).then(() => {}, () => {}));

test("cancel all takes a stop entry and leaves the position's stop-loss", async () => {
  await mock.placeOrder("pacifica", order({ stopLoss: { triggerPrice: "1" } }));
  await mock.placeOrder("pacifica", order({ kind: { type: "stop", triggerPrice: "9999", limitPrice: null } }));
  expect((await orders()).filter((o) => o.triggerPrice).map((o) => o.reduceOnly).sort()).toEqual([false, true]);
  await mock.cancelAll("pacifica", "SOL");
  expect((await orders()).map((o) => [o.triggerPrice, o.reduceOnly])).toEqual([[1, true]]);
});

test("leverage follows the last order that set one", async () => {
  await mock.placeOrder("pacifica", order({ leverage: 3 }));
  await mock.placeOrder("pacifica", order({}));
  expect(await mock.leverage("pacifica", "SOL")).toBe(3);
  expect(await mock.leverage("phoenix", "SOL")).toBeNull();
});

test("a close realizes the position's PnL, after the fee on Pacifica", async () => {
  await mock.placeOrder("pacifica", order({ symbol: "BTC", side: "buy", size: { unit: "base", value: "0.05" }, reduceOnly: true }));
  const [fill] = await mock.fills("pacifica");
  expect(fill.symbol).toBe("BTC");
  expect(fill.pnlUsd).toBeCloseTo((98_400 - fill.price) * 0.05 - fill.feeUsd, 4);
});
