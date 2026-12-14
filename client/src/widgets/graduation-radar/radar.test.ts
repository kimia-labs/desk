import { expect, test } from "bun:test";
import type { GraduationRow, LaunchEvent } from "@/model";
import { graduated, radar } from "./radar";

const NOW = 10_000;
const row = (mint: string, graduationPct: number, completedAt?: number): GraduationRow => ({
  pool: { address: `${mint}-pool`, dex: "pump-fun", name: mint, baseMint: mint, baseSymbol: mint, quoteMint: "SOL", quoteSymbol: "SOL", priceUsd: 1 },
  graduationPct,
  completedAt,
});
const grad = (mint: string, at: number): LaunchEvent => ({ kind: "launchpad_graduated", mint, at });

test("near is >= 80% by pct; fresh is graduated within the hour, newest first", () => {
  const rows = [row("a", 81), row("b", 97), row("c", 79.9), row("d", 100, NOW - 60), row("e", 100, NOW - 3_601), row("f", 100, NOW - 10)];
  const { near, fresh } = radar(rows, [], NOW);
  expect(near.map((r) => r.pool.baseMint)).toEqual(["b", "a"]);
  expect(fresh.map((r) => r.pool.baseMint)).toEqual(["f", "d"]);
});

test("completed without a timestamp is not near", () => {
  const done = row("g", 100);
  done.pool.launchpad = { graduationPct: 100, completed: true };
  expect(radar([done], [], NOW).near).toEqual([]);
});

test("live G4 graduation moves a token from near to fresh", () => {
  const rows = [row("a", 95), row("b", 90)];
  const live = [grad("a", NOW - 5), { ...grad("b", NOW), kind: "launchpad_new" as const }];
  const { near, fresh } = radar(rows, live, NOW);
  expect(near.map((r) => r.pool.baseMint)).toEqual(["b"]);
  expect(fresh).toEqual([{ ...rows[0], completedAt: NOW - 5 }]);
});

test("alerts only fire for tokens that were near", () => {
  const fresh = [row("a", 100, NOW), row("z", 100, NOW)];
  expect(graduated(new Set(["a", "b"]), fresh).map((r) => r.pool.baseMint)).toEqual(["a"]);
});
