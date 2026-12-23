import { expect, test } from "bun:test";
import type { Candle, JournalEntry } from "@/model";
import { executionReport, perpFair, slippage, spotFair } from "./execution";

const bar = (time: number, close: number): Candle => ({
  time,
  open: close,
  high: close,
  low: close,
  close,
  volume: 1,
});

const entry = (e: Partial<JournalEntry>): JournalEntry => ({
  id: "x",
  at: 0,
  venue: "pacifica",
  market: { venue: "pacifica", symbol: "SOL" },
  side: "buy",
  size: 1,
  fillPx: 100,
  fee: 0,
  ...e,
});

test("slippage: buy above fair and sell below fair both cost", () => {
  expect(slippage("buy", 101, 100, 2)).toEqual({ bps: 100, costUsd: 2 });
  expect(slippage("sell", 99, 100, 2)).toEqual({ bps: 100, costUsd: 2 });
  expect(slippage("sell", 101, 100, 1).bps).toBe(-100);
});

test("spot fair: last bar before floor(t), never the bar at floor(t)", () => {
  const t = 1000.7;
  expect(spotFair([bar(998, 1), bar(999, 2), bar(1000, 9)], t)).toBe(2);
});

test("spot fair: falls back up to 60 s, none older", () => {
  expect(spotFair([bar(941, 5), bar(1000, 9)], 1000)).toBe(5);
  expect(spotFair([bar(939, 5), bar(1000, 9)], 1000)).toBeUndefined();
});

test("perp fair: pre-trade mid, else mark labelled", () => {
  expect(perpFair(entry({ preMid: 100, preMark: 101 }))).toEqual({
    px: 100,
    basis: "mid",
  });
  expect(perpFair(entry({ preMark: 101 }))).toEqual({ px: 101, basis: "mark" });
  expect(perpFair(entry({}))).toBeUndefined();
});

test("report: totals, medians, excluded count", () => {
  const spot = {
    venue: "solana" as const,
    market: { venue: "solana" as const, symbol: "MINT" },
  };
  const rows = [
    entry({ id: "a", preMid: 100, fillPx: 101 }),
    entry({ id: "b", preMid: 100, fillPx: 103, size: 20 }),
    entry({ id: "c", ...spot, side: "sell", fillPx: 9, blockTime: 1000 }),
    entry({ id: "d", ...spot, blockTime: 2000 }),
  ];
  const candles = { c: [bar(999, 10)], d: [bar(1000, 10)] } as Record<string, Candle[]>;
  const r = executionReport(rows, (e) => candles[e.id] ?? []);
  expect(r.rows.map((x) => x.entry.id)).toEqual(["a", "b", "c"]);
  expect(r.excluded).toBe(1);
  expect(r.totalCostUsd).toBeCloseTo(1 + 60 + 1);
  expect(r.medianBps.byVenue).toEqual({ pacifica: 200, solana: 1000 });
  expect(r.medianBps.bySize).toEqual({ "< $1k": 550, "$1k–10k": 300 });
});

test("median time per venue: untimed (older) trades are left out, unpriced ones count", () => {
  const r = executionReport([entry({ latencyMs: 100 }), entry({ latencyMs: 300 }), entry({ latencyMs: 900, preMid: 100 }), entry({}), entry({ venue: "phoenix" })], () => []);
  expect(r.medianMs).toEqual({ pacifica: 300 });
});

test("spot without a swap time is priced against its quote", () => {
  const r = executionReport([entry({ venue: "solana", preMark: 100, fillPx: 101 })], () => []);
  expect(r.rows[0]).toMatchObject({ basis: "mark", bps: 100 });
});
