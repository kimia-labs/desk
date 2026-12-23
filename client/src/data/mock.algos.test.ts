import { beforeAll, expect, test } from "bun:test";
import type { AlgoSpec } from "@/gen";
import type { DataSource } from "./source";

let mock: DataSource;

beforeAll(async () => {
  const store = new Map<string, string>();
  globalThis.localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  } as Storage;
  mock = (await import("./mock")).mockSource;
  await mock.walletCreate("test password 123", true);
});

const spec = (kind: AlgoSpec["kind"], size = "1"): AlgoSpec => ({ venue: "pacifica", symbol: "SOL", side: "buy", size, reduceOnly: false, kind });
const schedule = { durationSecs: 600, slices: 4, jitterPct: 0, irregular: false };

test("mock swarm fills every lot at once", async () => {
  const a = await mock.algoStart(spec({ type: "swarm", lots: 5, irregular: false }));
  expect(a.status).toBe("done");
  expect(Number(a.filled)).toBeCloseTo(1);
  expect(a.childOrders).toBe(5);
});

test("mock TWAP fires its first slice now, then pauses, resumes and cancels", async () => {
  const a = await mock.algoStart(spec({ type: "twap", schedule, slice: "market" }));
  expect(a.status).toBe("running");
  expect(Number(a.filled)).toBeCloseTo(0.25);
  await mock.algoPause(a.id);
  expect((await mock.algoList()).find((x) => x.id === a.id)?.status).toBe("paused");
  expect((await mock.algoResume(a.id)).status).toBe("running");
  await mock.algoCancel(a.id);
  expect((await mock.algoList()).find((x) => x.id === a.id)?.status).toBe("cancelled");
  await expect(mock.algoCancel(a.id)).rejects.toMatchObject({ kind: "rejected" });
});

test("mock Scale Side rests its ladder and ends", async () => {
  const curve = { shape: "linear", skew: 0.5 } as const;
  const a = await mock.algoStart(spec({ type: "scale_side", orders: 3, offsetBps: 25, rangeBps: 100, priceCurve: curve, sizeCurve: curve, postOnly: true }));
  expect(a).toMatchObject({ status: "done", childOrders: 3 });
  const resting = (await mock.account("pacifica")).openOrders.filter((o) => o.symbol === "SOL" && o.orderType === "limit");
  expect(resting.length).toBeGreaterThanOrEqual(3);
});

test("mock stops rest with the right open-order type", async () => {
  const outcomes = await mock.placeOrders("pacifica", [
    { clientId: "s1", symbol: "SOL", side: "sell", kind: { type: "stop", triggerPrice: "100", limitPrice: "99" }, size: { unit: "base", value: "0.1" }, reduceOnly: false },
    { clientId: "s2", symbol: "SOL", side: "sell", kind: { type: "stop", triggerPrice: "100" }, size: { unit: "base", value: "0.1" }, reduceOnly: false },
  ]);
  expect(outcomes.map((o) => o.result?.status)).toEqual(["open", "open"]);
  const types = (await mock.account("pacifica")).openOrders.filter((o) => o.clientId === "s1" || o.clientId === "s2").map((o) => o.orderType);
  expect(types).toEqual(["stop_limit", "stop_market"]);
}, 10_000);

test("mock trail: its stop rests when it starts, and it needs a position", async () => {
  const trail = (symbol: string, side: "buy" | "sell"): AlgoSpec => ({ venue: "pacifica", symbol, side, size: "1", reduceOnly: true, kind: { type: "trail", distanceBps: 100 } });
  const held = (await mock.account("pacifica")).positions[0];
  const closing = held.side === "long" ? "sell" : "buy";
  const a = await mock.algoStart(trail(held.symbol, closing));
  const stop = (await mock.account("pacifica")).positions.find((p) => p.symbol === held.symbol)?.stopLoss;
  expect(a.status).toBe("running");
  expect(stop).toBeGreaterThan(0);
  expect(a.message).toBe(`stop at ${stop}`);
  await mock.algoCancel(a.id);
  await expect(mock.algoStart(trail(held.symbol, closing === "sell" ? "buy" : "sell"))).rejects.toMatchObject({ kind: "rejected" });
}, 10_000);
