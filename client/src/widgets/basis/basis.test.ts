import { expect, test } from "bun:test";
import type { DerivTicker, Ticker } from "@/model";
import { baseOf, basisRows, bps } from "./basis";

const cg = (exchange: string, price: number, indexPrice?: number, extra: Partial<DerivTicker> = {}): DerivTicker => ({
  exchange,
  symbol: "SOL",
  coinId: "solana",
  price,
  indexPrice,
  basisCg: 999,
  ...extra,
});
const ticker = (mark: number, indexPrice?: number) =>
  ({
    marketId: "pacifica:SOL",
    last: 0,
    mark,
    indexPrice,
    change24h: 0,
  }) as Ticker;

test("bps sign: premium positive, discount negative", () => {
  expect(bps(101, 100)).toBeCloseTo(100);
  expect(bps(99, 100)).toBeCloseTo(-100);
  expect(bps(100, undefined)).toBeUndefined();
  expect(bps(100, 0)).toBeUndefined();
});

test("own venues price both legs from their ticker, others from one CoinGecko row", () => {
  const rows = basisRows(
    [cg("pacifica", 200, 150, { fundingApr: 0.3 }), cg("hyperliquid", 101, 100), cg("bybit", 101)],
    [{ venue: "pacifica", symbol: "SOL", ticker: ticker(100.5, 100) }],
  );
  expect(rows.map((r) => r.exchange)).toEqual(["pacifica", "hyperliquid", "bybit"]);
  expect(rows[0].basisBps).toBeCloseTo(50);
  expect(rows[0].fundingApr).toBe(0.3);
  expect(rows[1].basisBps).toBeCloseTo(100);
  // no index in the same row: no basis, never basisCg
  expect(rows[2].basisBps).toBeUndefined();
});

test("own venue without its ticker is skipped, not filled from CoinGecko", () => {
  const rows = basisRows([cg("phoenix", 101, 100)], [{ venue: "phoenix", symbol: "SOL" }]);
  expect(rows).toEqual([]);
});

test("on-chain basis vs Solana spot; none without spot", () => {
  const [row] = basisRows([cg("hyperliquid", 202, 200)], [], 200);
  expect(row.onchainBps).toBeCloseTo(100);
  expect(basisRows([cg("hyperliquid", 202, 200)], [])[0].onchainBps).toBeUndefined();
});

test("base symbol strips quote suffixes, keeps multiplier contracts apart", () => {
  expect(["SOL", "SOLUSDT", "SOL-PERP", "sol_usdc", "SOL/USD"].map(baseOf)).toEqual(["SOL", "SOL", "SOL", "SOL", "SOL"]);
  expect(baseOf("1000BONKUSDT")).toBe("1000BONK");
});
