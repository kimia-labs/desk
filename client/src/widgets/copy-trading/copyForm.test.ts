import { beforeAll, expect, test } from "bun:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { initSource, source } from "@/data/source";
import { LogRow, RISK } from ".";
import { copyLimits, EMPTY_DRAFT, stopText, toConfig, toDraft, type CopyDraft } from "./copyForm";

beforeAll(() => initSource("mock"));

const FEE = { level: "off", maxLamports: 0 } as const;
const WALLET = "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM";
const draft = (part: Partial<CopyDraft> = {}) => ({ ...EMPTY_DRAFT, address: WALLET, ...part });
const valid = (part?: Partial<CopyDraft>) => {
  const c = toConfig(draft(part), FEE);
  if (typeof c === "string") throw new Error(c);
  return c;
};

test("a draft becomes a config and back", () => {
  const c = valid({ blocklist: "BONK, abc  def", slippage: "0.5" });
  expect(c).toMatchObject({ size: { type: "fixed", value: 25 }, slippageBps: 50, blocklist: ["BONK", "abc", "def"], name: "9WzD…AWWM" });
  expect(toConfig(toDraft(c), FEE)).toEqual(c);
});

test("bad limits are named, not saved", () => {
  const bad: Partial<CopyDraft>[] = [{ address: "x" }, { source: "hyperliquid" }, { size: "" }, { size: "-1" }, { maxTrade: "101" }, { sizeType: "percent", size: "120" }, { maxDrift: "30" }, { slippage: "6" }];
  for (const part of bad) expect(typeof toConfig(draft(part), FEE)).toBe("string");
});

test("a perp follow gets a stop-loss unless it is cleared; one saved without keeps none", () => {
  const perps = { source: "hyperliquid", address: `0x${"a".repeat(40)}` } as const;
  const c = valid(perps);
  expect(c.stopLossPct).toBe(5);
  expect(toConfig(toDraft(c), FEE)).toEqual(c);
  const without = { ...c, stopLossPct: null };
  expect(toConfig(toDraft(without), FEE)).toEqual(without);
  expect(valid().stopLossPct).toBeNull();
  for (const stopLoss of ["0", "51", "x"]) expect(typeof toConfig(draft({ ...perps, stopLoss }), FEE)).toBe("string");
  expect(stopText(c)).toContain("5% from its average entry");
  expect(stopText(without)).toContain("no stop-loss");
});

test("a follow starts off, shows copied and skipped trades with the reason, and Panic stops it", async () => {
  const [f] = (await source.copyAdd(valid())).follows;
  expect(f.on).toBe(false);
  const { log } = await source.copySetOn(f.id, true);
  expect(log.map((e) => e.status)).toEqual(["copied", "skipped"]);
  const html = renderToStaticMarkup(createElement(LogRow, { entry: log[1], name: "whale", now: Date.now() }));
  expect(html).toContain("Skipped");
  expect(html).toContain("from theirs");
  await source.autoStopAll();
  expect((await source.copyList()).follows[0].on).toBe(false);
  expect((await source.copyRemove(f.id)).follows).toHaveLength(0);
});

test("the texts are plain about the risk and when it can't act", () => {
  expect(RISK).toContain("lose all you allow");
  expect(copyLimits({ mode: "every_trade" })).toContain("can't copy");
  expect(copyLimits({ mode: "session", minutes: 30 })).toContain("30 min");
});
