import { expect, test } from "bun:test";
import type { TokenOverview } from "@/model";
import { spotStats } from "./spot";

test("spot stats: FDV, liquidity, age; dashes until loaded", () => {
  const now = 1_700_007_200_000;
  const overview = { fdvUsd: 1_500_000_000, liquidityUsd: 12_000, tokenCreatedAt: 1_700_000_000 } as TokenOverview;
  expect(spotStats(overview, now).map((s) => s.value)).toEqual(["$1.50B", "$12.0k", "2h"]);
  expect(spotStats(undefined, now).map((s) => s.value)).toEqual(["—", "—", "—"]);
});
