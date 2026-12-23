import { expect, test } from "bun:test";
import type { PairState, SpotHit, TokenOverview } from "@/gen";
import type { Market, Position, Ticker } from "@/model";
import { arbRows, pairAlerts, pairCoin, pairMetrics, quote, spotLeg } from "@/lib/pairs";

const market = (venue: Market["venue"], symbol: string, extra: Partial<Market> = {}): Market => ({
  id: `${venue}:${symbol}`,
  venue,
  kind: "perp",
  symbol,
  name: `${symbol}-PERP`,
  decimals: 2,
  tick: 0.01,
  isolatedOnly: false,
  costs: { takerFee: venue === "phoenix" ? 0.00035 : 0.0004, makerFee: 0.00015, maintMargin: 0.025 },
  ...extra,
});
const ticker = (marketId: string, fundingLong: number, mark = 100): Ticker => ({ marketId, last: mark, mark, change24h: 0, fundingLong }) as Ticker;
const tickers = (...ts: Ticker[]) => Object.fromEntries(ts.map((t) => [t.marketId, t]));

test("quote: spread, APR, round-trip fees, break-even, net APR", () => {
  const q = quote(0.00001, 0.00005, 0.0004, 0.00035, 168);
  expect(q.spread).toBeCloseTo(0.00004);
  expect(q.spreadApr).toBeCloseTo(0.3504);
  expect(q.roundTripFee).toBeCloseTo(0.0015);
  expect(q.breakEvenHours).toBeCloseTo(37.5);
  expect(q.netApr).toBeCloseTo(0.3504 - (0.0015 * 8760) / 168);
  expect(quote(0.0001, 0.0001, 0.0004, 0.0004, 168).breakEvenHours).toBe(Infinity);
});

test("arbRows: both venues only, aliases, shorts the higher rate, sorted by net APR, isolated blocked", () => {
  const markets = [
    market("pacifica", "SOL"),
    market("phoenix", "SOL"),
    market("pacifica", "BTC"),
    market("phoenix", "BTC"),
    market("pacifica", "XAU"),
    market("phoenix", "GOLD", { isolatedOnly: true }),
    market("pacifica", "DOGE"),
    market("phoenix", "SKHY"),
    market("pacifica", "SKHYNIX"),
  ];
  const rows = arbRows(
    markets,
    tickers(
      ticker("pacifica:SOL", 0.0001),
      ticker("phoenix:SOL", -0.0001),
      ticker("pacifica:BTC", 0.00001),
      ticker("phoenix:BTC", 0.00003),
      ticker("pacifica:XAU", 0),
      ticker("phoenix:GOLD", 0),
    ),
    168,
  );
  expect(rows.map((r) => r.coin)).toEqual(["SOL", "BTC", "XAU"]);
  expect([rows[0].short.venue, rows[0].long.venue]).toEqual(["pacifica", "phoenix"]);
  expect([rows[1].short.venue, rows[1].long.venue]).toEqual(["phoenix", "pacifica"]);
  expect(rows[0].quote!.spread).toBeCloseTo(0.0002);
  expect(rows[2].phoenix.symbol).toBe("GOLD");
  expect(rows[2].blocked).toContain("isolated");
  expect(rows[0].blocked).toBeUndefined();
});

const pair = (longSize: string, shortSize: string): PairState => ({
  id: "p1",
  long: { venue: "pacifica", symbol: "SOL", size: longSize, entry: 100, fundingUsd: 1.5, fundingEstimated: false },
  short: { venue: "phoenix", symbol: "SOL", size: shortSize, entry: 101, fundingUsd: 0.5, fundingEstimated: true },
  leverage: 2,
  maxSlippageBps: 30,
  status: "open",
  orders: 2,
  openedAt: 0,
  updatedAt: 0,
  fundingHour: 0,
});
const position = (venue: Position["venue"], side: Position["side"], size: number, liqPx?: number): Position =>
  ({ venue, kind: "perp", symbol: "SOL", side, size, entry: 100, mark: 100, uPnl: 0, margin: 0, liqPx, equityUsd: 0 }) as Position;

test("pairMetrics: uPnL, funding, net delta, drift, liq distance", () => {
  const t = tickers(ticker("pacifica:SOL", 0.00001, 110), ticker("phoenix:SOL", 0.00003, 110));
  const m = pairMetrics(pair("2", "2"), [position("pacifica", "long", 2, 60), position("phoenix", "short", 1.8, 105)], t);
  expect(m.long.uPnl).toBeCloseTo(20);
  expect(m.short.uPnl).toBeCloseTo(-18);
  expect(m.uPnl).toBeCloseTo(2);
  expect(m.fundingUsd).toBeCloseTo(2);
  expect(m.fundingEstimated).toBe(true);
  expect(m.netDelta).toBeCloseTo(0.2);
  expect(m.drift).toBeCloseTo(0.1);
  expect(m.long.liqDistance).toBeCloseTo(50 / 110);
  expect(m.short.liqDistance).toBeCloseTo(5 / 110);
  expect(m.spread).toBeCloseTo(0.00002);
  expect(pairAlerts(m)).toEqual(["liquidation", "drift"]);
});

test("pairMetrics: wrong-side position counts as 0; flipped spread alerts", () => {
  const t = tickers(ticker("pacifica:SOL", 0.0001), ticker("phoenix:SOL", 0));
  const m = pairMetrics(pair("1", "1"), [position("pacifica", "long", 1), position("phoenix", "long", 1)], t);
  expect(m.netDelta).toBe(1);
  expect(m.short.liqDistance).toBeUndefined();
  expect(pairAlerts(m)).toEqual(["drift", "spread"]);
  const hedged = pairMetrics(pair("1", "1"), [position("pacifica", "long", 1), position("phoenix", "short", 1)], tickers());
  expect(pairAlerts(hedged)).toEqual([]);
});

test("spot long: held without a position, earns no funding, named by the perp", () => {
  const spot: PairState = { ...pair("1", "1"), long: { venue: "solana", symbol: "Mint1", size: "1", entry: 100, fundingUsd: 0, fundingEstimated: false } };
  const m = pairMetrics(spot, [position("phoenix", "short", 1)], tickers(ticker("solana:Mint1", 0, 110), ticker("phoenix:SOL", 0.00002)));
  expect(m.long.uPnl).toBeCloseTo(10);
  expect(m.netDelta).toBe(0);
  expect(m.spread).toBeCloseTo(0.00002);
  expect(pairAlerts(m)).toEqual([]);
  expect(pairCoin(spot)).toBe("SOL");
});

test("spotLeg: CoinGecko's canonical Solana mint only", async () => {
  const hits = [
    { mint: "Fake", symbol: "Bonk", liquidityUsd: 9e9 },
    { mint: "Real", symbol: "BONK", liquidityUsd: 1e6 },
    { mint: "Other", symbol: "BONKY", liquidityUsd: 1e9 },
  ] as SpotHit[];
  const src = {
    spotSearch: async () => hits,
    tokenOverview: async (mint: string) => ({ market: market("solana", mint, { kind: "spot" }), coinId: mint === "Other" ? undefined : "bonk" }) as TokenOverview,
    coin: async (id: string) => ({ id, symbol: "bonk", name: "Bonk", solanaMint: "Real" }),
  };
  expect(await spotLeg("BONK", src)).toEqual({ market: market("solana", "Real", { kind: "spot" }), coinId: "bonk" });
  expect(spotLeg("WIF", src)).rejects.toThrow("No CoinGecko-listed Solana token for WIF");
});
