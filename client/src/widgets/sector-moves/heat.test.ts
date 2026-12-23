import { expect, test } from "bun:test";
import { sector } from "@/data/mockCg/sector";
import { heat, strength } from "./heat";

test("heatmap from fixture: largest first, unmoved sectors dropped, capped", async () => {
  const rows = [...(await sector.sectors()), { id: "new", name: "New", marketCapUsd: 9e12, top3: [] }];
  expect(heat(rows, 10).map((t) => t.id)).toEqual(["meme-token", "real-world-assets-rwa", "solana-meme-coins"]);
  expect(heat(rows, 1)).toHaveLength(1);
  expect(strength(-0.05)).toBeCloseTo(0.5);
  expect(strength(0.25)).toBe(1);
});
