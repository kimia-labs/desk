import { expect, test } from "bun:test";
import type { Position } from "@/model";
import type { OrderLine } from "./orderLines";
import { ema, pnlAt, rewardPerRisk, withPnl, zonesOf } from "./tradeZones";

const position = (side: "long" | "short") => ({ venue: "pacifica", symbol: "BTC", side, size: 0.5, entry: 100 }) as Position;
const line = (side: "long" | "short", leg: "takeProfit" | "stopLoss", price: number): OrderLine => ({
  id: leg,
  price,
  color: "",
  label: leg,
  draggable: true,
  action: { kind: "tpsl", leg, position: position(side), deskPrice: price },
});

test("P&L is signed by side", () => {
  expect(pnlAt(position("long"), 120)).toBe(10);
  expect(pnlAt(position("short"), 120)).toBe(-10);
  expect(withPnl([line("long", "stopLoss", 90)])[0].label).toContain("5.00");
});

test("one zone per position, at the shown prices", () => {
  const zones = zonesOf([line("long", "takeProfit", 130), line("long", "stopLoss", 90)]);
  expect(zones).toEqual([{ entry: 100, isLong: true, takeProfit: 130, stopLoss: 90 }]);
  expect(rewardPerRisk(zones[0])).toBe(3);
});

test("no ratio without both levels, or with the stop already in profit", () => {
  expect(rewardPerRisk({ entry: 100, isLong: true, takeProfit: 130 })).toBeNull();
  expect(rewardPerRisk({ entry: 100, isLong: true, takeProfit: 130, stopLoss: 105 })).toBeNull();
  expect(rewardPerRisk({ entry: 100, isLong: false, takeProfit: 80, stopLoss: 110 })).toBe(2);
});

test("ema starts on the first value and follows", () => {
  expect(ema([10, 10, 10], 12)).toEqual([10, 10, 10]);
  expect(ema([0, 3], 2)[1]).toBe(2);
});
