import { beforeAll, expect, test } from "bun:test";

let updates: typeof import("./updates");
let source: import("@/data/source").DataSource;

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  source = await (await import("@/data/source")).initSource("mock");
  updates = await import("./updates");
});

test("looking for an update installs nothing; the click does", async () => {
  await updates.announceUpdate();
  const { status } = updates.useUpdates.getState();
  expect(status).toMatchObject({ configured: true, current: "0.1.0", available: { version: "0.2.0" } });
  expect((await source.updateCheck()).current).toBe("0.1.0");
  await updates.installUpdate("0.2.0");
  expect(updates.useUpdates.getState()).toMatchObject({ isBusy: false, status: { current: "0.2.0", available: null } });
});
