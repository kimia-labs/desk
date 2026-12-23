import { expect, test } from "bun:test";
import { tokens } from "./tokens";

test("virtuals filter returns only virtuals pools, top volume first", async () => {
  const rows = await tokens.poolFilter({ dexes: ["virtuals-solana"], sort: "h24_volume_usd_desc" });
  expect(rows.length).toBeGreaterThan(1);
  expect(rows.every((p) => p.dex === "virtuals-solana")).toBe(true);
  const vols = rows.map((p) => p.volume24hUsd ?? 0);
  expect(vols).toEqual([...vols].sort((a, b) => b - a));
});
