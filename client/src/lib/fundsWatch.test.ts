import { afterEach, beforeEach, expect, jest, spyOn, test } from "bun:test";
import type { VenueAccount } from "@/model";
import type { FundsStep } from "./funds";

globalThis.window ??= globalThis as never;
const data = await import("@/data/source");
const source = await data.initSource("mock");
const { useAccount } = await import("@/store/account");
const { readBalance, watchCredit } = await import("./fundsWatch");

const flush = async (ms: number) => {
  jest.advanceTimersByTime(ms);
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
let balance = 0;
let account = spyOn(source, "account");
beforeEach(() => {
  jest.useFakeTimers();
  balance = 100;
  account = spyOn(source, "account").mockImplementation(async () => ({ collateralUsd: balance }) as VenueAccount);
});
afterEach(() => {
  account.mockRestore();
  jest.useRealTimers();
});

test("an unloaded balance is not zero; a venue without an account is", async () => {
  account.mockImplementation(async () => ({}) as VenueAccount);
  await expect(readBalance("pacifica", "deposit")).rejects.toThrow("not loaded");
  account.mockRejectedValue({ kind: "network", message: "down" });
  await expect(readBalance("pacifica", "deposit")).rejects.toMatchObject({ kind: "network" });
  account.mockRejectedValue({ kind: "not_onboarded", message: "x" });
  expect(await readBalance("pacifica", "deposit")).toBe(0);
});

test("a slow deposit is still followed after two minutes", async () => {
  const steps: FundsStep[] = [];
  void watchCredit("pacifica", "deposit", 50, 100, (s) => steps.push(s));
  for (let i = 0; i < 24; i++) await flush(5_000);
  expect(steps).toEqual(["slow"]);
  balance = 150;
  await flush(30_000);
  expect(steps).toEqual(["slow", "done"]);
});

test("watching stops when the wallet changes", async () => {
  const steps: FundsStep[] = [];
  const { wallet } = useAccount.getState();
  void watchCredit("pacifica", "deposit", 50, 100, (s) => steps.push(s));
  useAccount.setState({ wallet: { ...wallet, pubkey: "other" } });
  balance = 150;
  await flush(5_000);
  await flush(5_000);
  expect(steps).toEqual([]);
  useAccount.setState({ wallet });
});
