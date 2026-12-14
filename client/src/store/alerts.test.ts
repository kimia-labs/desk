import { beforeAll, expect, test } from "bun:test";

let alerts: typeof import("./alerts");

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  alerts = await import("./alerts");
});

test("pushAlert keeps history and drops a repeat within 60 s", () => {
  expect(alerts.pushAlert("price", "k", "SOL above 150", 1_000)).toBe(true);
  expect(alerts.pushAlert("price", "k", "SOL above 150", 30_000)).toBe(false);
  expect(alerts.pushAlert("price", "k", "SOL above 150", 61_000)).toBe(true);
  expect(alerts.useAlerts.getState().history.map((h) => h.at)).toEqual([61_000, 1_000]);
});
