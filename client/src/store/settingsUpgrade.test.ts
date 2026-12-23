import { expect, spyOn, test } from "bun:test";

// the browser reads saved settings while the store is being made, so the upgrade runs mid-module
test("settings an older Desk saved load, so Desk starts", async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  const { persistStorage } = await import("@/lib/persist");
  const read = spyOn(persistStorage!, "getItem").mockReturnValue({ state: { onboarded: true, hotkeys: { closeFocused: "Shift+C" } }, version: 6 });
  const { useSettings } = await import(`./settings?fresh=${Date.now()}`);
  read.mockRestore();
  expect(useSettings.persist.hasHydrated()).toBe(true);
  expect(useSettings.getState().onboarded).toBe(true);
});
