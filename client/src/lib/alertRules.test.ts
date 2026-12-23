import { expect, test } from "bun:test";
import type { LaunchEvent, Position, Ticker, Trade } from "@/model";
import type { ArbRow } from "@/lib/pairs";
import { active, fired, suppressed, type AlertRule, type Snapshot } from "./alertRules";

const snap = (s: Partial<Snapshot>): Snapshot => ({ since: 0, tickers: {}, arb: [], trades: {}, launches: [], positions: [], ...s });
const ticker = (last: number) => ({ "pacifica:SOL": { marketId: "pacifica:SOL", last } as Ticker });
const step = (rule: AlertRule, before: Partial<Snapshot>, after: Partial<Snapshot>) => [...fired(active(rule, snap(before)), active(rule, snap(after))).keys()];

test("price rule fires on the cross only, not while it stays past the level", () => {
  const rule: AlertRule = { id: "r", kind: "price", marketId: "pacifica:SOL", label: "SOL-PERP", above: true, px: 150 };
  expect(step(rule, { tickers: ticker(149) }, { tickers: ticker(151) })).toEqual(["price:pacifica:SOL:above:150"]);
  expect(step(rule, { tickers: ticker(151) }, { tickers: ticker(152) })).toEqual([]);
  expect(step({ ...rule, above: false }, { tickers: ticker(151) }, { tickers: ticker(149) })).toHaveLength(1);
});

test("a condition already true when its data loads is not a cross", () => {
  const rule: AlertRule = { id: "r", kind: "price", marketId: "pacifica:SOL", label: "SOL-PERP", above: true, px: 150 };
  expect(step(rule, {}, { tickers: ticker(151) })).toEqual([]);
  const quoted = [{ coin: "SOL", quote: { spreadApr: 0.6 } } as ArbRow];
  expect(step({ id: "r", kind: "funding", minApr: 0.5 }, { arb: [{ coin: "SOL" } as ArbRow] }, { arb: quoted })).toEqual([]);
});

test("funding rule fires when a coin's spread APR reaches the minimum", () => {
  const rule: AlertRule = { id: "r", kind: "funding", minApr: 0.5 };
  const arb = (spreadApr: number) => [{ coin: "SOL", quote: { spreadApr } } as ArbRow];
  expect(step(rule, { arb: arb(0.4) }, { arb: arb(0.6) })).toEqual(["funding:SOL:0.5"]);
  expect(step(rule, { arb: [] }, { arb: [{ coin: "SOL" } as ArbRow] })).toEqual([]);
});

test("whale rule fires once per new trade at or above the size", () => {
  const rule: AlertRule = { id: "r", kind: "whale", marketId: "solana:MINT", label: "BONK-SPOT", minUsd: 10_000 };
  const t = (time: number, usd: number): Trade => ({ price: 1, size: usd, side: "buy", time, liquidation: false, usd });
  const before = { trades: { "solana:MINT": [t(1, 50_000)] } };
  const after = { trades: { "solana:MINT": [t(3, 5_000), t(2, 20_000), t(1, 50_000)] } };
  expect(step(rule, before, after)).toEqual(["whale:solana:MINT:2:buy:20000"]);
  expect(step(rule, {}, { ...after, since: 3 })).toEqual([]);
});

test("launch rule fires on new launches, graduated only when asked", () => {
  const l = (mint: string, kind: LaunchEvent["kind"]): LaunchEvent => ({ mint, kind, at: 1 });
  const after = { launches: [l("A", "launchpad_new"), l("B", "launchpad_graduated")] };
  expect(step({ id: "r", kind: "launch", graduatedOnly: false }, {}, after)).toEqual(["launch:A:launchpad_new", "launch:B:launchpad_graduated"]);
  expect(step({ id: "r", kind: "launch", graduatedOnly: true }, {}, after)).toEqual(["launch:B:launchpad_graduated"]);
});

test("liquidation rule fires when a perp comes within the distance", () => {
  const rule: AlertRule = { id: "r", kind: "liquidation", distance: 0.1 };
  const p = (liqPx: number): Position => ({ venue: "phoenix", kind: "perp", symbol: "SOL", side: "long", size: 1, entry: 100, mark: 100, uPnl: 0, margin: 10, equityUsd: 10, liqPx });
  expect(step(rule, { positions: [p(80)] }, { positions: [p(92)] })).toEqual(["liquidation:phoenix:SOL:long"]);
});

test("same key within 60 s is suppressed", () => {
  const history = [{ key: "k", at: 1_000 }];
  expect(suppressed(history, "k", 60_999)).toBe(true);
  expect(suppressed(history, "k", 61_000)).toBe(false);
  expect(suppressed(history, "other", 2_000)).toBe(false);
});
