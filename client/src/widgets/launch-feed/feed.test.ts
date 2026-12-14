import { expect, test } from "bun:test";
import type { LaunchEvent } from "@/model";
import { feed, type Row } from "./feed";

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
