import { expect, test } from "bun:test";
import type { Market, Position } from "@/model";

globalThis.window ??= globalThis as never;
globalThis.localStorage ??= { getItem: () => null, setItem() {}, removeItem() {} } as unknown as Storage;
const { leverageChanges, leverageText, ticketLeverage } = await import("./leverage");

const market = (venue: Market["venue"], maxLeverage = 20) => ({ id: `${venue}:SOL`, venue, symbol: "SOL", kind: "perp", maxLeverage }) as Market;
const [HL, PAC, PHX] = [market("hyperliquid"), market("pacifica"), market("phoenix")];
const open = (venue: Market["venue"]) => ({ venue, kind: "perp", symbol: "SOL", side: "long", size: 1 }) as Position;

test("the venue's leverage is the default and only the trader's pick is sent", () => {
  expect(ticketLeverage(HL, 12, undefined, false)).toEqual({ value: 12, toSend: undefined, isKnown: true });
  expect(ticketLeverage(HL, 12, 3, false)).toEqual({ value: 3, toSend: 3, isKnown: true });
  expect(ticketLeverage(HL, undefined, undefined, false)).toEqual({ value: 5, toSend: undefined, isKnown: false });
  expect(ticketLeverage(market("hyperliquid", 3), undefined, undefined, false).value).toBe(3);
});

test("a reduce-only order and Phoenix never get a leverage", () => {
  expect(ticketLeverage(PAC, 12, 3, true).toSend).toBeUndefined();
  expect(ticketLeverage(PHX, undefined, 3, false).toSend).toBeUndefined();
});

test("an isolated Phoenix order says how much margin goes with it, a cross one never", () => {
  const isolated = { ...PHX, isolatedOnly: true };
  expect(ticketLeverage(isolated, undefined, 4, false)).toEqual({ value: 4, toSend: 4, isKnown: true });
  // unpicked: the size shown is worked out at 5x, so 5x is sent
  expect(ticketLeverage(isolated, undefined, undefined, false).toSend).toBe(5);
  expect(ticketLeverage(isolated, undefined, 4, true).toSend).toBeUndefined();
});

test("a change on an open position is announced", () => {
  expect(leverageChanges([HL], HL, [open("hyperliquid")], 10, 5)).toEqual(["Changes leverage on your open SOL position on Hyperliquid from 10x to 5x"]);
  expect(leverageChanges([PAC], HL, [open("pacifica")], 10, 5)).toEqual(["Changes leverage on your open SOL position on Pacifica to 5x"]);
  expect(leverageChanges([HL], HL, [open("hyperliquid")], 5, 5)).toEqual([]);
  expect(leverageChanges([HL], HL, [open("pacifica")], 10, 5)).toEqual([]);
  expect(leverageChanges([PHX], PHX, [open("phoenix")], undefined, 5)).toEqual([]);
  expect(leverageChanges([HL], HL, [open("hyperliquid")], 10, undefined)).toEqual([]);
});

test("the review names a leverage only when it is real", () => {
  const picked = ticketLeverage(HL, 10, 5, false);
  expect(leverageText([PHX], PHX, ticketLeverage(PHX, undefined, 5, false))).toBe("Set by Phoenix");
  expect(leverageText([HL, PHX], HL, picked)).toBe("5x, except Phoenix");
  expect(leverageText([HL], HL, ticketLeverage(HL, 10, undefined, false))).toBe("10x");
  expect(leverageText([PAC], HL, ticketLeverage(HL, 10, undefined, false))).toBe("Venue setting");
});
