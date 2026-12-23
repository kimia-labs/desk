import { expect, test } from "bun:test";
import type { OptionIv } from "@/model";
import { STRIKES, volGrid } from "./volGrid";

const opt = (expiry: string, strike: number, iv: number, isCall = strike >= 100): OptionIv => ({ expiry, strike, iv, isCall, forward: 100 });
const NOW = Date.UTC(2026, 11, 23, 8);

test("interpolates between listed strikes, leaves the rest empty, soonest expiry first", () => {
  const rows = volGrid([opt("26MAR27", 80, 0.8), opt("26MAR27", 100, 0.6), opt("1JAN27", 90, 0.7), opt("1JAN27", 110, 0.5)], NOW);
  expect(rows.map((r) => [r.expiry, r.days])).toEqual([["1JAN27", 9], ["26MAR27", 93]]);
  const at = (row: number, x: number) => rows[row].iv[STRIKES.indexOf(x)];
  expect(at(1, 0.9)).toBeCloseTo(0.7);
  expect(at(1, 0.7)).toBeNull(); // below the lowest listed strike
  expect(at(1, 1.3)).toBeNull(); // above the highest
});

test("drops in-the-money options, near expiries and unreadable dates", () => {
  expect(volGrid([opt("26MAR27", 80, 9, true), opt("24DEC26", 100, 0.6), opt("soon", 100, 0.6)], NOW)).toEqual([]);
});
