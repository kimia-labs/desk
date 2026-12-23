import { expect, test } from "bun:test";
import type { Fill, Venue } from "@/model";
import { cutShort, fetchFills } from "./fills";

const fill = (venue: Venue, id: string): Fill => ({ id, venue, symbol: "SOL", side: "buy", price: 1, size: 1, feeUsd: 0, at: 1 });

test("one venue failing keeps the others, its own last fills, and its name", async () => {
  const old = fill("phoenix", "old");
  const r = await fetchFills(
    async (v) => {
      if (v === "phoenix") throw { kind: "network", message: "down" };
      if (v === "hyperliquid") throw { kind: "not_onboarded", message: "no account" };
      return [fill(v, "new")];
    },
    { phoenix: [old], pacifica: [] },
  );
  expect(r.byVenue).toEqual({ pacifica: [fill("pacifica", "new")], phoenix: [old], hyperliquid: [] });
  expect(r.failed).toEqual([{ venue: "phoenix", message: "down" }]);
});

test("a venue that never answered is not loaded", async () => {
  const r = await fetchFills(async () => Promise.reject(new Error("x")), {});
  expect(r.byVenue).toEqual({});
  expect(r.failed).toHaveLength(3);
});

test("PnL is after fees on every venue, and never twice", async () => {
  const r = await fetchFills(async (v) => [{ ...fill(v, "1"), pnlUsd: 10, feeUsd: 1 }], {});
  expect([r.byVenue.pacifica, r.byVenue.phoenix, r.byVenue.hyperliquid].map((f) => f![0].pnlUsd)).toEqual([10, 9, 9]);
});

test("a full page that starts inside the period is cut short", () => {
  const page = Array.from({ length: 100 }, (_, i) => ({ ...fill("pacifica", String(i)), at: 1_000 + i }));
  expect(cutShort(page, 500)).toEqual(["pacifica"]);
  expect(cutShort(page, 1_050)).toEqual([]);
  expect(cutShort(page.slice(1), 500)).toEqual([]);
});
