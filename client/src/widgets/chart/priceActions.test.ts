import { expect, test } from "bun:test";
import { alertAt, exitLegAt, hasStopEntries, stopSideAt } from "./priceActions";

test("the losing side of the mark is a stop-loss, the winning side a take-profit", () => {
  const long = { side: "long" as const, mark: 100 };
  const short = { side: "short" as const, mark: 100 };
  expect(exitLegAt(long, 95)).toBe("stopLoss");
  expect(exitLegAt(long, 105)).toBe("takeProfit");
  expect(exitLegAt(short, 95)).toBe("takeProfit");
  expect(exitLegAt(short, 105)).toBe("stopLoss");
  expect(exitLegAt(long, 100)).toBeNull();
  expect(exitLegAt({ ...long, mark: 0 }, 5)).toBeNull();
});

test("a stop entry buys above the last price and sells below, never at once", () => {
  expect(stopSideAt(101, 100)).toBe("long");
  expect(stopSideAt(99, 100)).toBe("short");
  expect(stopSideAt(100, 100)).toBeNull();
  expect(stopSideAt(100, undefined)).toBeNull();
  expect(hasStopEntries("phoenix")).toBe(false);
});

test("an alert waits for the price to get there", () => {
  expect(alertAt(110, 100)).toEqual({ px: 110, above: true });
  expect(alertAt(90, 100)).toEqual({ px: 90, above: false });
  expect(alertAt(100, 100)).toBeNull();
  expect(alertAt(90, undefined)).toBeNull();
});
