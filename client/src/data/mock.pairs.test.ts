import { beforeAll, expect, test } from "bun:test";
import type { PairSpec } from "@/gen";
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

const spec = (over: Partial<PairSpec> = {}): PairSpec => ({
  long: { venue: "phoenix", symbol: "SOL" },
  short: { venue: "pacifica", symbol: "SOL" },
  size: "0.5",
  leverage: 3,
  maxSlippageBps: 30,
  autoClose: false,
  ...over,
});

test("mock pair opens both legs, lists, closes once", async () => {
  const p = await mock.pairOpen(spec());
  expect(p.status).toBe("open");
  expect([p.long.size, p.short.size]).toEqual(["0.5", "0.5"]);
  expect((await mock.pairs())[0].id).toBe(p.id);
  expect((await mock.pairClose(p.id)).status).toBe("closed");
  await expect(mock.pairClose(p.id)).rejects.toMatchObject({ kind: "rejected" });
});

test("mock pair refuses bad specs before sending", async () => {
  await expect(mock.pairOpen(spec({ leverage: 99 }))).rejects.toMatchObject({ kind: "rejected" });
  await expect(mock.pairOpen(spec({ short: { venue: "phoenix", symbol: "SOL" } }))).rejects.toMatchObject({ kind: "rejected" });
});

test("mock Pacifica deposit enforces the 10 USDC minimum", async () => {
  await mock.confirmSensitive("test password 123");
  await expect(mock.pacificaDeposit("5")).rejects.toMatchObject({ kind: "rejected" });
  await mock.confirmSensitive("test password 123");
  expect(await mock.pacificaDeposit("10")).toHaveLength(88);
});
