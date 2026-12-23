import { expect, test } from "bun:test";
import type { VenueTwap } from "@/gen";

globalThis.window ??= globalThis as never;
globalThis.localStorage ??= { getItem: () => null, setItem() {}, removeItem() {} } as unknown as Storage;
const { quitText } = await import("./quitText");
const { autoCancelState } = await import("@/overlays/settings/sections/VenueOrderRows");

const twap: VenueTwap = { venue: "hyperliquid", id: "1", symbol: "SOL", side: "buy", size: 2, filled: 0, minutes: 60, reduceOnly: false, startedAt: 0 };
const on = { minutes: 15, onQuit: false, cancelsAt: Date.now() + 900_000 };

test("a TWAP the venue runs is said to go on, and nothing is paused for it", () => {
  const t = quitText(0, [twap]);
  expect(t).toMatchObject({ title: "Quit Desk?", confirmLabel: "Quit" });
  expect(t.description).toContain("TWAP Buy 2.00 SOL on Hyperliquid keeps trading after you quit");
  expect(quitText(2, [twap]).confirmLabel).toBe("Pause and quit");
  expect(quitText(1, []).description).not.toContain("Hyperliquid");
});

test("the text never promises stop-losses that auto-cancel will take", () => {
  // turning it off has just failed
  expect(quitText(0, [], on).description).toContain("stop-losses too");
  expect(quitText(0, [], on).description).not.toContain("stay open");
  // the trader asked for it to stay on
  expect(quitText(1, [twap], { ...on, onQuit: true }).description).toContain("stop-losses too");
  // otherwise Desk turns it off while quitting
  expect(quitText(1, [], on).description).toContain("so do stop-losses");
});

test("auto-cancel shows the venue's refusal", () => {
  expect(autoCancelState({ minutes: null, onQuit: false })).toBe("Off.");
  expect(autoCancelState({ ...on, problem: "not enough volume traded" })).toBe("Not working now: not enough volume traded");
  expect(autoCancelState({ minutes: 15, onQuit: false, cancelsAt: null })).toContain("waiting");
});
