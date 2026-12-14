import { expect, test } from "bun:test";
import type { LaunchEvent } from "@/model";
import { feed, unscored, type Row } from "./feed";

const ev = (mint: string, at: number, dex = "pump-fun", extra: Partial<Row> = {}): Row => ({ kind: "launchpad_new", mint, dex, at, ...extra });

test("merges live and backfill: newest first, one row per mint, launchpads only", () => {
  const live: LaunchEvent[] = [ev("a", 30), ev("b", 20, "orca")];
  const backfill = [ev("a", 10), ev("c", 25, "letsbonk-fun")];
  expect(feed(live, backfill, {}).map((r) => r.mint)).toEqual(["a", "c"]);
});

test("dex chips narrow the feed", () => {
  const rows = [ev("a", 3), ev("b", 2, "moonshot"), ev("c", 1, "bags-fm")];
  expect(feed(rows, [], { dexes: ["moonshot", "bags-fm"] }).map((r) => r.mint)).toEqual(["b", "c"]);
});

test("hide toggles drop only rows known to fail", () => {
  const rows = [ev("nsfw", 4, "pump-fun", { isNsfw: true }), ev("low", 3, "pump-fun", { gtScore: 19 }), ev("ok", 2, "pump-fun", { gtScore: 20 }), ev("unknown", 1)];
  expect(feed(rows, [], { hideNsfw: true }).map((r) => r.mint)).toEqual(["low", "ok", "unknown"]);
  expect(feed(rows, [], { hideLowScore: true }).map((r) => r.mint)).toEqual(["nsfw", "ok", "unknown"]);
});

test("scores fill unknown rows so the hide toggles work on live data", () => {
  const rows = [ev("nsfw", 3), ev("low", 2), ev("unknown", 1)];
  const scores = { nsfw: { mint: "nsfw", isNsfw: true }, low: { mint: "low", gtScore: 5 } };
  expect(feed(rows, [], { hideNsfw: true, hideLowScore: true }, scores).map((r) => r.mint)).toEqual(["unknown"]);
});

test("only the newest 10 visible rows without a score are worth a lookup", () => {
  const rows = Array.from({ length: 12 }, (_, i) => ev(`m${i}`, 100 - i));
  expect(unscored(rows, { m0: { mint: "m0", gtScore: 50 } })).toEqual(["m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9"]);
});
