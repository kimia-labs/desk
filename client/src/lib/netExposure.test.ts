import { expect, test } from "bun:test";
import type { PairLeg, PairState } from "@/gen";
import type { Market, Position, Ticker, VenueAccount } from "@/model";

// netExposure pulls in tradeActions and its persisted stores, which read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { coinOf, flattenPlan, isSettling, netAfter, netExposures, netText, reduceOnlyDelta } = await import("./netExposure");

const pos = (venue: Position["venue"], symbol: string, side: Position["side"], size: number, mark = 100): Position => ({
  venue, kind: "perp", symbol, side, size, entry: mark, mark, uPnl: 0, margin: 10, equityUsd: 10,
});
const market = (extra: Partial<Market> = {}) => ({ lot: 0.01, tick: 0.01, decimals: 2, ...extra }) as Market;
const ticker = { last: 100, mark: 100 } as Ticker;
const venue = (v: VenueAccount["venue"], status: VenueAccount["status"] = "ok"): VenueAccount => ({ venue: v, status, equityUsd: 0, uPnl: 0, positions: [], openOrders: [] });
const VENUES = [venue("pacifica"), venue("phoenix"), venue("hyperliquid", "needs_key"), venue("jupiter_predict", "disconnected")];

/** Orders as "venue side size", or the block reason. */
function plan(positions: Position[], markets: Partial<Record<Position["venue"], Partial<Market>>> = {}, venues = VENUES, pairs: PairState[] | null = []) {
  const p = flattenPlan(netExposures(positions)[0], venues, pairs, (q) => ({ market: market(markets[q.venue]), ticker }));
  if ("blocked" in p) return p.blocked;
  expect(p.orders.every((o) => o.order.reduceOnly && o.order.kind.type === "market" && o.order.size.unit === "base")).toBe(true);
  return { orders: p.orders.map((o) => `${o.position.venue} ${o.order.side} ${o.order.size.value}`), left: p.left };
}

test("coinOf: thousands and Phoenix aliases, other names untouched", () => {
  expect(coinOf({ venue: "pacifica", symbol: "kBONK" })).toEqual({ coin: "BONK", units: 1000 });
  expect(coinOf({ venue: "hyperliquid", symbol: "1000PEPE" })).toEqual({ coin: "PEPE", units: 1000 });
  expect(coinOf({ venue: "phoenix", symbol: "GOLD" })).toEqual({ coin: "XAU", units: 1 });
  expect(coinOf({ venue: "hyperliquid", symbol: "GOLD" }).coin).toBe("GOLD");
  expect(coinOf({ venue: "pacifica", symbol: "KAITO" }).coin).toBe("KAITO");
});

test("net: mixed venues, aliases, thousands, predictions ignored", () => {
  const nets = netExposures([
    pos("phoenix", "SOL", "short", 8, 101),
    pos("pacifica", "SOL", "long", 12, 100),
    pos("pacifica", "XAU", "long", 1, 4000),
    pos("phoenix", "GOLD", "short", 3, 4000),
    pos("pacifica", "kBONK", "long", 5, 0.02),
    pos("hyperliquid", "BONK", "short", 2000, 0.00002),
    { ...pos("jupiter_predict", "sol-300", "yes", 500, 0.2), kind: "prediction" },
  ]);
  expect(nets.map((n) => [n.coin, n.size, n.legs.length])).toEqual([["SOL", 4, 2], ["XAU", -2, 2], ["BONK", 3000, 2]]);
  expect(nets[0].price).toBeCloseTo((12 * 100 + 8 * 101) / 20);
  expect(nets[0].legs[0].position.venue).toBe("pacifica");
  expect(nets[2].price).toBeCloseTo(0.00002);
});

test("net: float dust is flat, unknown mark has no price", () => {
  const [flat] = netExposures([pos("pacifica", "SOL", "long", 0.1), pos("hyperliquid", "SOL", "long", 0.2), pos("phoenix", "SOL", "short", 0.3)]);
  expect(flat.size).toBe(0);
  expect(netText(flat.size)).toBe("flat");
  expect(netExposures([pos("pacifica", "SOL", "long", 1), pos("phoenix", "SOL", "short", 2, 0)])[0].price).toBeUndefined();
  expect(netExposures([])).toEqual([]);
});

test("netAfter: adds, flips and lands on flat", () => {
  const [net] = netExposures([pos("pacifica", "SOL", "long", 0.3)]);
  expect(netText(netAfter(net, 1.2))).toBe("long 1.50");
  expect(netText(netAfter(net, -1.3))).toBe("short 1.00");
  expect(netAfter(net, -(0.1 + 0.2))).toBe(0);
});

test("flatten: reduces the larger side only, biggest leg first", () => {
  expect(plan([pos("pacifica", "SOL", "long", 12), pos("phoenix", "SOL", "short", 8)])).toEqual({ orders: ["pacifica sell 4"], left: 0 });
  expect(plan([pos("pacifica", "SOL", "long", 1), pos("phoenix", "SOL", "short", 3)])).toEqual({ orders: ["phoenix buy 2"], left: 0 });
  // one leg isn't enough: 6 + 5 long vs 2 short
  expect(plan([pos("hyperliquid", "SOL", "long", 5), pos("pacifica", "SOL", "long", 6), pos("phoenix", "SOL", "short", 2)])).toEqual({ orders: ["pacifica sell 6", "hyperliquid sell 3"], left: 0 });
});

test("flatten: sizes go out in the venue's units", () => {
  expect(plan([pos("pacifica", "kBONK", "long", 5000, 0.02), pos("hyperliquid", "BONK", "short", 2_000_000, 0.00002)], { pacifica: { lot: 1 } })).toEqual({ orders: ["pacifica sell 3000"], left: 0 });
});

test("flatten: floors to the lot and reports the rest", () => {
  const p = plan([pos("pacifica", "SOL", "long", 2.5), pos("phoenix", "SOL", "short", 1.13)], { pacifica: { lot: 0.1 } });
  expect(p).toMatchObject({ orders: ["pacifica sell 1.3"] });
  expect((p as { left: number }).left).toBeCloseTo(0.07);
});

test("flatten: nothing under a lot, minimum size or minimum notional; a whole leg may be under the notional", () => {
  const legs = [pos("pacifica", "SOL", "long", 1.05), pos("phoenix", "SOL", "short", 1)];
  expect(plan(legs, { pacifica: { lot: 0.1 } })).toBe("Below the minimum order");
  expect(plan(legs, { pacifica: { minSize: 0.1 } })).toBe("Below the minimum order");
  expect(plan(legs, { pacifica: { minNotionalUsd: 10 } })).toBe("Below the minimum order");
  expect(plan([pos("pacifica", "SOL", "long", 0.05)], { pacifica: { minNotionalUsd: 10 } })).toEqual({ orders: ["pacifica sell 0.05"], left: 0 });
});

test("flatten: blocked without a mark, ticker or market, on a price gap, and while a perp venue is behind", () => {
  const legs = [pos("pacifica", "SOL", "long", 2), pos("phoenix", "SOL", "short", 1)];
  const [net] = netExposures(legs);
  expect(plan([legs[0], { ...legs[1], mark: 0 }])).toBe("Waiting for prices");
  expect(flattenPlan(net, VENUES, [], () => ({ market: market() }))).toEqual({ blocked: "Waiting for prices" });
  expect(flattenPlan(net, VENUES, [], () => ({ ticker }))).toEqual({ blocked: "Waiting for prices" });
  expect(plan([legs[0], { ...legs[1], mark: 110 }])).toBe("Venue prices differ over 5%");
  expect(plan(legs, {}, [venue("pacifica"), venue("phoenix", "disconnected")])).toBe("Phoenix not up to date");
});

test("flatten: blocked while a held pair has a perp leg in the coin", () => {
  const leg = (venue: PairLeg["venue"], symbol: string) => ({ venue, symbol, size: "1" }) as PairLeg;
  const pair = (long: PairLeg, short: PairLeg, status: PairState["status"] = "open") => ({ id: "p", long, short, status }) as PairState;
  const legs = [pos("pacifica", "XAU", "long", 3), pos("phoenix", "GOLD", "short", 1)];
  const withPairs = (pairs: PairState[] | null) => plan(legs, {}, VENUES, pairs);
  const perps = [leg("pacifica", "XAU"), leg("phoenix", "GOLD")] as const;
  const sent = { orders: ["pacifica sell 2"], left: 0 };
  for (const status of ["opening", "open", "closing", "unhedged"] as const) expect(withPairs([pair(...perps, status)])).toBe("Part of an open pair");
  expect(withPairs([pair(leg("solana", "GoldMint"), leg("phoenix", "GOLD"))])).toBe("Part of an open pair");
  expect(withPairs([pair(...perps, "closed"), pair(...perps, "failed")])).toEqual(sent);
  expect(withPairs([pair(leg("pacifica", "SOL"), leg("phoenix", "SOL"))])).toEqual(sent);
  // a mint that reads like the coin is not a perp leg
  expect(withPairs([pair(leg("solana", "XAU"), leg("phoenix", "SOL"))])).toEqual(sent);
  expect(withPairs(null)).toBe("Checking open pairs");
});

test("reduceOnlyDelta: capped at this venue's position, nothing when it would add", () => {
  const positions = [pos("pacifica", "SOL", "long", 12), pos("phoenix", "SOL", "short", 8)];
  const on = (venue: Market["venue"]) => market({ venue, symbol: "SOL" });
  expect(reduceOnlyDelta(positions, on("pacifica"), -5)).toBe(-5);
  expect(reduceOnlyDelta(positions, on("pacifica"), -20)).toBe(-12);
  expect(reduceOnlyDelta(positions, on("phoenix"), 20)).toBe(8);
  expect(Math.abs(reduceOnlyDelta(positions, on("pacifica"), 5))).toBe(0);
  expect(Math.abs(reduceOnlyDelta(positions, on("hyperliquid"), -5))).toBe(0);
});

test("isSettling: until every sent leg moved, or time runs out", () => {
  const [a, b] = [pos("pacifica", "SOL", "long", 6), pos("hyperliquid", "SOL", "long", 5)];
  const sent = { legs: [a, b], until: 100 };
  expect(isSettling(undefined, [a], 0)).toBe(false);
  expect(isSettling({ legs: [a], until: Infinity }, [], 0)).toBe(true);
  expect(isSettling(sent, [b], 50)).toBe(true); // Pacifica closed, Hyperliquid not updated yet
  expect(isSettling(sent, [{ ...b, size: 2 }], 50)).toBe(false);
  expect(isSettling(sent, [a, b], 100)).toBe(false);
});
