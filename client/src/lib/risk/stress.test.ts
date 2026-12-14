import { expect, test } from "bun:test";
import type { Desk, Position } from "@/model";
import type { Exposure } from "./exposure";
import { PRESETS, stress } from "./stress";

const sol: Position = { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 10, entry: 150, mark: 150, uPnl: 0, margin: 0, equityUsd: 0 };
const desk = (equityUsd: number, positions: Position[] = [sol]): Desk => ({ totalEquityUsd: equityUsd, uPnl: 0, venues: [{ venue: "pacifica", status: "ok", equityUsd, uPnl: 0, positions, openOrders: [] }] });
const solExp: Exposure = { market: { venue: "pacifica", symbol: "SOL" }, usd: 1500, label: "SOL" };
const maint = () => 0.05;
const preset = (label: string) => PRESETS(new Set()).find((p) => p.label === label)!.shock;

test("SOL −20% on a 10-SOL long is −0.2 × notional", () => {
  const r = stress(desk(10_000), [solExp], preset("SOL −20%"), maint);
  expect(r.pnl).toBeCloseTo(-300, 9);
  expect(r.accounts).toEqual([{ venue: "pacifica", pnl: expect.closeTo(-300, 9), liquidated: false }]);
});

test("cross margin: shocked equity under maintenance liquidates and caps the loss at equity", () => {
  const r = stress(desk(100), [solExp], preset("All crypto −30%"), maint);
  expect(r.accounts[0]).toEqual({ venue: "pacifica", pnl: -100, liquidated: true });
  expect(r.pnl).toBe(-100);
});

test("wallet legs are linear; prediction max loss is added", () => {
  const yes: Position = { ...sol, venue: "jupiter_predict", kind: "prediction", side: "yes", size: 50, entry: 0.4 };
  const meme: Exposure = { market: { venue: "solana", symbol: "MEME" }, usd: 200 };
  const listed: Exposure = { market: { venue: "solana", symbol: "LISTED" }, usd: 200 };
  const d: Desk = { ...desk(0, []), venues: [...desk(0, []).venues, { venue: "jupiter_predict", status: "ok", equityUsd: 20, uPnl: 0, positions: [yes], openOrders: [] }] };
  const memes = PRESETS(new Set(["LISTED"])).find((p) => p.label === "Memecoins −50%")!.shock;
  const r = stress(d, [meme, listed], memes, maint);
  expect(r.predictionMaxLoss).toBe(20);
  expect(r.pnl).toBe(-100 - 20);
});
