import { expect, test } from "bun:test";

// The persisted stores read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { isDemo, startChosen } = await import("./boot");

const failing = (started: string[]) => async (kind: string) => {
  started.push(kind);
  if (kind !== "mock") throw new Error("ipc down");
  return kind;
};

test("the app never swaps a failed start for made-up data", async () => {
  const started: string[] = [];
  await expect(startChosen("server", failing(started), true)).rejects.toThrow("ipc down");
  expect(started).toEqual(["server"]);
});

test("the browser preview still falls back to the mock", async () => {
  expect(await startChosen("server", failing([]), false)).toBe("mock");
});

test("demo label: only mock data inside the app", () => {
  expect([isDemo("mock", true), isDemo("mock", false), isDemo("server", true)]).toEqual([true, false, false]);
});
