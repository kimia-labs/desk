import { beforeAll, expect, test } from "bun:test";
import { DEFAULT_SERVER_URL, serverUrlOr } from "@/data/source";

let migrate: (state: unknown, version: number) => { serverUrl: string };

beforeAll(async () => {
  globalThis.window ??= globalThis as never;
  globalThis.localStorage ??= { getItem: () => null, setItem: () => {}, removeItem: () => {} } as never;
  migrate = (await import("./settings")).migrateSettings;
});

test("saved server URL wins, empty falls back to the env default", () => {
  expect(serverUrlOr("https://desk.example/")).toBe("https://desk.example/");
  expect(serverUrlOr(" ")).toBe(DEFAULT_SERVER_URL);
  expect(serverUrlOr(undefined)).toBe(DEFAULT_SERVER_URL);
});

test("v6 drops the old hard-coded default so the env default applies", () => {
  expect(migrate({ serverUrl: "http://localhost:8080" }, 5).serverUrl).toBe("");
  expect(migrate({}, 4).serverUrl).toBe("");
  expect(migrate({ serverUrl: "https://mine.example" }, 5).serverUrl).toBe("https://mine.example");
});
