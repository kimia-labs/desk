import { beforeAll, expect, test } from "bun:test";
import { initSource, source } from "@/data/source";
import { commandLimits } from "./TelegramCommandsRow";

beforeAll(() => initSource("mock"));

test("commands are off by default, need a bot, and end with it", async () => {
  await expect(source.telegramCommandsSet(true)).rejects.toMatchObject({ kind: "rejected" });
  expect((await source.telegramConnect("1:abc")).commands).toBe(false);
  expect((await source.telegramCommandsSet(true)).commands).toBe(true);
  expect((await source.telegramGet()).commands).toBe(true);
  await source.telegramDisconnect();
  expect((await source.telegramGet()).commands).toBe(false);
});

test("the row says when Desk will refuse", () => {
  expect(commandLimits({ mode: "every_trade" })).toContain("refuse");
  expect(commandLimits({ mode: "session", minutes: 30 })).toContain("30 min");
  expect(commandLimits({ mode: "session", minutes: null })).not.toContain("locks after");
});
