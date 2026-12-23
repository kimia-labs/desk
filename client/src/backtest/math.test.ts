import { expect, test } from "bun:test";
import type { BtStats, BtTrade, Market, RunSpec } from "@/gen";
import {
  barCount,
  cohortCredits,
  cohortSpecOf,
  dotGrid,
  drawdowns,
  equityMarkers,
  equityPlot,
  insight,
  marketShort,
  outcomeCounts,
  pickable,
  presetRange,
  rangeLabel,
  specOf,
  specSubtitle,
  type CohortForm,
  type RunForm,
} from "./math";

const curve = (values: number[]) => values.map((equity, i) => ({ time: i * 3600, equity }));

test("drawdowns: each dip below the running peak, depth from that peak", () => {
  const dds = drawdowns(curve([100, 120, 90, 110, 130, 117, 140, 126]));
  expect(dds.map((d) => [d.start, d.trough, d.end])).toEqual([
    [1, 2, 4],
    [4, 5, 6],
    [6, 7, 7],
  ]);
  expect(dds[0].depth).toBeCloseTo(0.25);
  expect(dds[2].depth).toBeCloseTo(0.1);
  expect(drawdowns(curve([1, 2, 3]))).toEqual([]);
});

test("markers: start, peak/trough in time order, end", () => {
  const m = equityMarkers(curve([100, 120, 90, 110, 130, 125]));
  expect(m.map((x) => x.label)).toEqual(["Start", "Trough", "Peak", "End"]);
  expect(m[1].equity).toBe(90);
  expect(equityMarkers([])).toEqual([]);
});

test("plot: paths in the box, biggest dip flagged, shallow dips dropped", () => {
  const p = equityPlot(curve([100, 120, 90, 110, 130, 129.9]), 500, 100, 20)!;
  expect(p.x(5)).toBe(500);
  expect(p.y(130)).toBeLessThan(p.y(90));
  expect(p.y(130)).toBeGreaterThanOrEqual(20);
  expect(p.dips.length).toBe(1);
  expect(p.dips[0].worst).toBe(true);
  expect(equityPlot(curve([1]), 500, 100, 0)).toBeNull();
});

test("dot grid: 1 dot per trade, scaled past 400, every outcome kept", () => {
  expect(dotGrid({ win: 3, loss: 2, liquidated: 1, open: 0 })).toEqual({ per: 1, dots: ["win", "win", "win", "loss", "loss", "liquidated"] });
  const big = dotGrid({ win: 800, loss: 399, liquidated: 1, open: 0 });
  expect(big.per).toBe(3);
  expect(big.dots.filter((d) => d === "liquidated").length).toBe(1);
  expect(big.dots.length).toBeLessThanOrEqual(402);
});

const trade = (pnl: number, extra: Partial<BtTrade> = {}): BtTrade => ({
  market: "pacifica:BTC",
  side: "long",
  size: 1,
  entryTime: 0,
  entryPrice: 100,
  exitTime: 3600,
  exitPrice: 100 + pnl,
  pnl,
  fees: 0,
  funding: 0,
  liquidated: false,
  ...extra,
});
const stats = (fees = 0) => ({ fees }) as BtStats;

test("outcomes and insight", () => {
  const trades = [trade(10), trade(-5), trade(-50, { liquidated: true }), trade(3, { exitTime: undefined })];
  expect(outcomeCounts(trades)).toEqual({ win: 1, loss: 1, liquidated: 1, open: 1 });
  expect(insight(trades, stats())).toBe("1 liquidation cost −$50");
  expect(insight([trade(10, { fees: 5 })], stats(5))).toBe("Fees ate 33% of gross profit");
  expect(insight([trade(10), trade(-4, { side: "short" })], stats())).toBe("Longs +$10, shorts −$4");
  expect(insight([trade(10), trade(-4)], stats())).toBe("Average win +$10 vs average loss −$4");
  expect(insight([], stats())).toContain("No trades");
});

test("form → spec: checks, presets, inclusive custom end", () => {
  const now = Date.UTC(2026, 5, 1);
  const form: RunForm = { markets: ["pacifica:BTC"], interval: "1h", range: "custom", from: "2026-01-01", to: "2026-01-31", capital: "1000", slippageBps: "" };
  const spec = specOf(form, "s", now) as RunSpec;
  expect(spec.to - spec.from).toBe(31 * 86_400);
  expect(spec.slippageBps).toBe(0);
  expect(specOf({ ...form, to: "2025-12-01" }, "s", now)).toBe("Start date must be before the end date");
  expect(specOf({ ...form, from: "" }, "s", now)).toBe("Pick both dates");
  expect(specOf({ ...form, markets: [] }, "s", now)).toBe("Pick a market");
  expect(specOf({ ...form, capital: "0" }, "s", now)).toBe("Capital must be above 0");
  expect(specOf(form, null, now)).toBe("Pick a strategy");
  expect((specOf({ ...form, range: "1y" }, "s", now) as RunSpec).to).toBe(now / 1000);
});

test("labels and ranges", () => {
  const spec: RunSpec = { strategy: "s", markets: ["pacifica:BTC", "phoenix:ETH"], interval: "1h", from: 0, to: 90 * 86_400, capital: 10_000, slippageBps: 2 };
  expect(specSubtitle(spec)).toBe("BTC-PERP +1 · 1h · 90d · $10,000");
  expect(barCount(spec)).toBe(2160);
  expect(rangeLabel(0, 365 * 86_400)).toBe("1y");
  expect(rangeLabel(0, 548 * 86_400)).toBe("1.5y");
  const r = presetRange("30d", Date.UTC(2026, 0, 31, 10, 30));
  expect(r.to).toBe(Date.UTC(2026, 0, 31, 10) / 1000);
  expect(r.to - r.from).toBe(30 * 86_400);
});

test("pickable: perps and spot tokens, minus the chosen ones", () => {
  const m = (id: string, kind: Market["kind"]) => ({ id, kind, venue: id.split(":")[0] }) as Market;
  const markets = [m("pacifica:BTC", "perp"), m("solana:M1", "spot"), m("hyperliquid:@107", "spot"), m("jupiter_predict:X", "prediction"), m("pacifica:SOL", "perp")];
  expect(pickable(markets, ["pacifica:SOL"]).map((x) => x.id)).toEqual(["pacifica:BTC", "solana:M1"]);
});

test("marketShort: perps by coin, spot by shortened mint", () => {
  expect(marketShort("pacifica:BTC")).toBe("BTC-PERP");
  expect(marketShort("solana:9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump")).toBe("9BB6…pump-SPOT");
});

test("cohortSpecOf: launch window, horizon and pool cap; credits are pages per pool", () => {
  const form: RunForm = { markets: [], interval: "1m", range: "30d", from: "", to: "", capital: "100", slippageBps: "2" };
  const c: CohortForm = { from: "2026-01-01", to: "2026-01-02", horizon: "3d", maxPools: "10" };
  const spec = cohortSpecOf(form, c, "sma_cross");
  if (typeof spec === "string") throw new Error(spec);
  expect(spec.createdTo - spec.createdFrom).toBe(2 * 86_400 - 1);
  expect([spec.horizonSecs, spec.interval, spec.maxPools, spec.capital]).toEqual([3 * 86_400, "1m", 10, 100]);
  // 3d of 1m bars = 4320 bars = 5 pages per pool
  expect(cohortCredits(10, spec)).toBe(50);
  expect(cohortSpecOf(form, { ...c, maxPools: "41" }, "sma_cross")).toBe("Pools must be 1–40");
  expect(cohortSpecOf(form, { ...c, to: "2025-12-31" }, "sma_cross")).toBe("Launch start must be before the end");
  expect(cohortSpecOf(form, c, null)).toBe("Pick a strategy");
});
