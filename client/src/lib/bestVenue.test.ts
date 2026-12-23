import { describe, expect, test } from "bun:test";
import type { Book, Market, OrderAnswer, PerpVenue, Position, Ticker, VenueAccount } from "@/model";
import type { RouteInput, VenueState } from "./bestVenue";

// bestVenue pulls in the persisted stores through netExposure, which read window/localStorage at import.
const memory = new Map<string, string>();
Object.assign(globalThis, {
  window: globalThis,
  localStorage: {
    getItem: (k: string) => memory.get(k) ?? null,
    setItem: (k: string, v: string) => memory.set(k, v),
    removeItem: (k: string) => memory.delete(k),
  },
});
const { compareVenues, peersOf, recheckLeg, routeText, splitReport } = await import("./bestVenue");

const NOW = 1_000_000;
const LONG: RouteInput = { side: "long", size: 10, leverage: 5, reduceOnly: false };
type Ladder = [price: number, size: number][];
type Over = { bids?: Ladder; asks?: Ladder; market?: Partial<Market>; ticker?: Partial<Ticker>; account?: Partial<VenueAccount>; at?: number; feedAt?: number; fee?: number } & Partial<Pick<VenueState, "gate">> & { status?: "live" | "error" };

const marketOn = (venue: PerpVenue, over: Partial<Market> = {}, fee = 0) =>
  ({ id: `${venue}:SOL`, venue, kind: "perp", symbol: "SOL", name: "SOL-PERP", decimals: 2, tick: 0.01, lot: 0.01, maxLeverage: 20, isolatedOnly: false, costs: { takerFee: fee, makerFee: 0, maintMargin: 0.02 }, ...over }) as Market;

/** Free, deep and flat at 100 unless told otherwise. */
function venue(name: PerpVenue, o: Over = {}): VenueState {
  const market = marketOn(name, o.market, o.fee);
  const levels = (ls: Ladder) => ls.map(([price, size]) => ({ price, size, venue: name }));
  const book: Book = { bids: levels(o.bids ?? [[99.99, 1000]]), asks: levels(o.asks ?? [[100.01, 1000]]), updatedAt: o.at ?? NOW };
  return {
    market,
    book,
    ticker: { marketId: market.id, last: 100, mark: 100, change24h: 0, fundingLong: 0, updatedAt: NOW, ...o.ticker } as Ticker,
    feed: { status: o.status ?? "live", updatedAt: o.feedAt ?? NOW },
    account: { venue: name, status: "ok", equityUsd: 1e6, uPnl: 0, positions: [], openOrders: [], availableUsd: 1e6, ...o.account },
    gate: o.gate,
  };
}
const position = (venue: PerpVenue, side: "long" | "short", size: number) => ({ venue, kind: "perp", symbol: "SOL", side, size, mark: 100 }) as Position;
const compare = (vs: VenueState[], input: Partial<RouteInput> = {}) => compareVenues(vs, vs[0].market, { ...LONG, ...input }, NOW);
const reasons = (vs: VenueState[], input: Partial<RouteInput> = {}) => compare(vs, input).rows.map((r) => r.reason);
const bestOf = (vs: VenueState[], input: Partial<RouteInput> = {}) => compare(vs, input).best?.legs[0].market.venue;

describe("cost", () => {
  test("walks the book and adds slippage, fee and 8h funding", () => {
    const v = venue("pacifica", { asks: [[100.1, 4], [100.2, 6]], bids: [[99.9, 1]], fee: 0.0004, ticker: { fundingLong: 0.0001 } });
    const leg = compare([v]).best!.legs[0];
    const fill = (4 * 100.1 + 6 * 100.2) / 10;
    expect(leg.fill).toBeCloseTo(fill);
    expect(leg.slippageUsd).toBeCloseTo((fill - 100) * 10);
    expect(leg.feeUsd).toBeCloseTo(fill * 10 * 0.0004);
    expect(leg.fundingUsd).toBeCloseTo(fill * 10 * 0.0001 * 8);
    expect(leg.costUsd).toBeCloseTo(leg.slippageUsd + leg.feeUsd + leg.fundingUsd);
    expect(leg.marginUsd).toBeCloseTo((fill * 10) / 5);
  });

  test("the lower fee wins at equal prices, the better price wins at equal fees", () => {
    expect(bestOf([venue("pacifica", { fee: 0.0004 }), venue("phoenix", { fee: 0.00035 })])).toBe("phoenix");
    expect(bestOf([venue("pacifica", { asks: [[100.05, 100]] }), venue("phoenix")])).toBe("phoenix");
    expect(bestOf([venue("pacifica", { bids: [[99.9, 100]] }), venue("phoenix")], { side: "short" })).toBe("phoenix");
  });

  test("positive funding costs longs and pays shorts", () => {
    const vs = [venue("pacifica", { ticker: { fundingLong: 0.0001 } }), venue("phoenix", { ticker: { fundingLong: -0.0001 } })];
    expect(bestOf(vs)).toBe("phoenix");
    expect(bestOf(vs, { side: "short" })).toBe("pacifica");
    expect(compare(vs).rows[1].route!.costUsd).toBeLessThan(compare(vs).rows[0].route!.costUsd);
  });

  test("rows keep the given order and the order of size zero has none", () => {
    expect(compare([venue("pacifica", { fee: 0.01 }), venue("phoenix")]).rows.map((r) => r.market.venue)).toEqual(["pacifica", "phoenix"]);
    expect(compare([venue("pacifica")], { size: 0 })).toEqual({ rows: [] });
  });
});

describe("left out, with a reason", () => {
  const ok = venue("pacifica");
  const cases: [string, Over, Partial<RouteInput>?][] = [
    ["Isolated margin only", { market: { isolatedOnly: true } }],
    ["Not linked", { account: { status: "needs_key" } }],
    ["Account not set up", { gate: "not_onboarded" }],
    ["Needs a beta code", { gate: "beta_required" }],
    ["Not in your region", { gate: "geo_blocked" }],
    ["Not connected", { status: "error" }],
    ["Account out of date", { account: { status: "stale" } }],
    ["Prices out of date", { at: NOW - 10_001 }],
    ["Prices out of date", { at: NOW + 10_001 }],
    ["Prices out of date", { feedAt: NOW - 10_001 }],
    ["Book too thin", { asks: [] }],
    ["Book too thin", { asks: [[100.01, 9]] }],
    // enough size, but past the 0.5% cap the order carries
    ["Book too thin", { asks: [[100.01, 9], [101, 100]] }],
    ["Book too thin", { ticker: { mark: 99 } }],
    ["No funding rate", { ticker: { fundingLong: undefined } }],
    ["Max 3x", { market: { maxLeverage: 3 } }, { setLeverage: 5 }],
    ["Minimum 20 SOL", { market: { minSize: 20 } }],
    ["Minimum $5000", { market: { minNotionalUsd: 5000 } }],
    ["Minimum 40 SOL", { market: { lot: 40 } }],
    ["Not enough margin", { account: { availableUsd: 200 } }],
    ["Balance unknown", { account: { availableUsd: undefined } }],
    ["Price over 5% away", { bids: [[110, 100]], asks: [[110.1, 100]], ticker: { mark: 110 } }],
    ["Stop loss must be below entry", { bids: [[99.8, 100]], asks: [[99.85, 100]] }, { stopLoss: { trigger: 99.9 } }],
  ];
  for (const [reason, over, input] of cases) {
    test(reason, () => {
      const c = compare([ok, venue("phoenix", over)], input);
      expect(c.rows[1].reason).toBe(reason);
      expect(c.best?.legs.map((l) => l.market.venue)).toEqual(["pacifica"]);
      expect(c.split).toBeUndefined();
    });
  }

  test("a coarse size step rounds down and shows what is really sent, it doesn't refuse the venue", () => {
    // $100 at 196.61 on a 0.01 step
    const at = { bids: [[196.6, 100]], asks: [[196.61, 100]], ticker: { mark: 196.6 } } satisfies Over;
    const [route] = compare([venue("pacifica", at)], { size: 100 / 196.61 }).rows.map((r) => r.route);
    expect(route?.size).toBe(0.5);
    expect(route!.legs[0].fill * route!.size).toBeCloseTo(98.305);
    expect(reasons([venue("pacifica", at)], { size: 0.004 })).toEqual(["Minimum 0.01 SOL"]);
  });

  test("nothing usable: no best, no split", () => {
    const c = compare([venue("pacifica", { at: 0 }), venue("phoenix", { status: "error" })]);
    expect([c.best, c.split]).toEqual([undefined, undefined]);
  });

  test("no account or no book yet", () => {
    expect(reasons([{ ...ok, account: undefined }, { ...ok, book: undefined }])).toEqual(["Account not loaded", "Waiting for prices"]);
  });
});

describe("split", () => {
  // each venue has 6 cheap, then 0.3% worse
  const shallow: Over = { asks: [[100.01, 6], [100.31, 1000]] };

  test("uses the cheap levels of both and beats either one", () => {
    const c = compare([venue("pacifica", shallow), venue("phoenix", shallow)]);
    expect(c.split!.legs.map((l) => l.size).sort()).toEqual([4, 6]);
    expect(c.split!.costUsd).toBeLessThan(c.best!.costUsd);
    expect(c.split!.savesUsd).toBeCloseTo(4 * 0.3);
    expect(routeText(c.split!)).toMatch(/^6 on Pacifica \+ 4 on Phoenix$/);
  });

  test("not offered when one venue is as good, or the saving is dust", () => {
    expect(compare([venue("pacifica"), venue("phoenix")]).split).toBeUndefined();
    const dust: Over = { asks: [[100.01, 9.9], [100.31, 1000]] };
    expect(compare([venue("pacifica", dust), venue("phoenix", dust)]).split).toBeUndefined();
  });

  test("not offered when the other venue's fee eats the saving", () => {
    expect(compare([venue("pacifica", shallow), venue("phoenix", { ...shallow, fee: 0.005 })]).split).toBeUndefined();
  });

  test("a leg below its venue's minimum is never sent", () => {
    expect(compare([venue("pacifica", shallow), venue("phoenix", { ...shallow, market: { minNotionalUsd: 500 } })]).split).toBeUndefined();
    const three = compare([venue("pacifica", shallow), venue("phoenix", { asks: [[100, 2]], market: { minSize: 3 } }), venue("hyperliquid", shallow)]);
    expect(three.split!.legs.map((l) => l.market.venue)).toEqual(["pacifica", "hyperliquid"]);
  });

  test("legs land on their own lots and never add up to more than asked", () => {
    const c = compare([venue("pacifica", { asks: [[100.01, 6.7], [100.31, 1000]], market: { lot: 0.5 } }), venue("phoenix", { ...shallow, market: { lot: 0.001 } })], { size: 10.337 });
    const [a, b] = c.split!.legs;
    expect([a.size, b.size]).toEqual([6.5, 3.837]);
  });

  test("each leg stays within its venue's margin", () => {
    const poor: Over = { account: { availableUsd: 130 } };
    const c = compare([venue("pacifica", poor), venue("phoenix", poor)]);
    expect(c.rows.map((r) => r.reason)).toEqual(["Not enough margin", "Not enough margin"]);
    expect(c.best).toBeUndefined();
    expect(c.split!.size).toBe(10);
    expect(c.split!.savesUsd).toBeUndefined();
    for (const l of c.split!.legs) expect(l.marginUsd + l.feeUsd).toBeLessThanOrEqual(130);
  });

  test("not even a split when the venues together are too thin", () => {
    expect(compare([venue("pacifica", { asks: [[100.01, 4]] }), venue("phoenix", { asks: [[100.01, 5]] })]).split).toBeUndefined();
  });

  test("three legs only when the third pays for itself", () => {
    const deep: Over = { asks: [[100.01, 5], [100.31, 1000]] };
    const c = compare([venue("pacifica", deep), venue("phoenix", deep), venue("hyperliquid", { asks: [[100.009, 0.5], [100.31, 1000]] })]);
    expect(c.split!.legs).toHaveLength(2);
    const third = compare([venue("pacifica", deep), venue("phoenix", deep), venue("hyperliquid", deep)], { size: 15 });
    expect(third.split!.legs.map((l) => l.size)).toEqual([5, 5, 5]);
  });

  test("a stale venue is never part of it", () => {
    expect(compare([venue("pacifica", shallow), venue("phoenix", { ...shallow, at: 0 })]).split).toBeUndefined();
  });
});

describe("reduce-only", () => {
  const closeLong: Partial<RouteInput> = { side: "short", reduceOnly: true };
  const holding = (name: PerpVenue, side: "long" | "short", size: number, over: Over = {}) => venue(name, { ...over, account: { positions: [position(name, side, size)], availableUsd: 0 } });

  test("only venues holding the opposite position, up to its size, margin or not", () => {
    const vs = [holding("pacifica", "long", 12), holding("phoenix", "short", 12), holding("hyperliquid", "long", 3)];
    expect(reasons(vs, closeLong)).toEqual([undefined, "No position to reduce", "Only 3 to reduce"]);
    expect(bestOf(vs, closeLong)).toBe("pacifica");
  });

  test("a close larger than each position splits within both", () => {
    const c = compare([holding("pacifica", "long", 7), holding("phoenix", "long", 4)], closeLong);
    expect(c.best).toBeUndefined();
    expect(c.split!.legs.map((l) => l.size).sort()).toEqual([3, 7]);
    expect(c.split!.legs.every((l) => l.marginUsd === 0)).toBe(true);
  });

  test("closing a whole small position skips the dollar minimum, part of it doesn't", () => {
    const min = { market: { minNotionalUsd: 2000 } };
    expect(reasons([holding("pacifica", "long", 10, min)], closeLong)).toEqual([undefined]);
    expect(reasons([holding("pacifica", "long", 11, min)], closeLong)).toEqual(["Minimum $2000"]);
  });

  test("a region block still lets a position be reduced", () => {
    expect(reasons([holding("pacifica", "long", 10, { gate: "geo_blocked" })], closeLong)).toEqual([undefined]);
  });
});

test("last look: stale, or worse than the cap, stops the leg; better or a little worse goes", () => {
  const [leg] = compare([venue("pacifica")]).best!.legs;
  const at = (over: Over) => recheckLeg(leg, LONG, venue("pacifica", over), NOW);
  expect(at({})).toBeNull();
  expect(at({ asks: [[100.2, 100]] })).toBeNull();
  expect(at({ asks: [[98, 100]], bids: [[97.9, 100]], ticker: { mark: 98 } })).toBeNull();
  expect(at({ asks: [[101, 100]], bids: [[100.9, 100]], ticker: { mark: 101 } })).toMatch(/^Price moved 0\.99% against you$/);
  expect(at({ at: 0 })).toBe("Prices out of date");
  expect(at({ asks: [[100.01, 1]] })).toBe("Book too thin");
  expect(recheckLeg(leg, LONG, undefined, NOW)).toBe("Market not found");
});

test("peers: every venue's perp for the coin, aliases in, other units out", () => {
  const m = (id: string, kind = "perp") => ({ id, venue: id.split(":")[0], symbol: id.split(":")[1], kind }) as Market;
  const all = [m("pacifica:XAU"), m("phoenix:GOLD"), m("hyperliquid:XAU"), m("solana:XAU", "spot"), m("pacifica:kBONK"), m("phoenix:BONK")];
  expect(peersOf(all[0], all).map((x) => x.id)).toEqual(["pacifica:XAU", "phoenix:GOLD", "hyperliquid:XAU"]);
  expect(peersOf(all[4], all).map((x) => x.id)).toEqual(["pacifica:kBONK"]);
  expect(peersOf(all[3], all)).toEqual([]);
});

test("report: says exactly what filled on each venue", () => {
  const shallow: Over = { asks: [[100.01, 6], [100.31, 1000]] };
  const [a, b] = compare([venue("pacifica", shallow), venue("phoenix", shallow)]).split!.legs;
  const filled = (size: number, status: OrderAnswer["status"] = "filled"): OrderAnswer => ({ clientId: "c", venueOrderId: null, status, filledSize: size, avgPrice: 100.01, txSignature: null, message: null });
  expect(splitReport("Long 10 SOL", [{ leg: a, answer: filled(6) }, { leg: b, answer: filled(4) }])).toEqual({
    isDone: true,
    text: "Filled · Long 10 SOL. Pacifica: filled 6 @ $100.01. Phoenix: filled 4 @ $100.01.",
  });
  expect(splitReport("Long 10 SOL", [{ leg: a, answer: filled(2, "partially_filled") }, { leg: b, error: { kind: "rejected", message: "slippage" } }])).toEqual({
    isDone: false,
    text: "Filled 2 of 10 · Long 10 SOL. Pacifica: filled 2 of 6 @ $100.01. Phoenix: 4 failed (slippage). Nothing is sent again on its own.",
  });
  expect(splitReport("Long 10 SOL", [{ leg: a, answer: filled(6) }, { leg: b, error: { kind: "unknown", message: "timeout" } }]).text).toBe(
    "Filled 6 of 10 · Long 10 SOL. Pacifica: filled 6 @ $100.01. Phoenix: 4 not confirmed. Check the unconfirmed order in the ticket before placing more.",
  );
});
