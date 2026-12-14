import { expect, test } from "bun:test";
import type { Book, Market, SpotQuote, SpotQuoteRequest } from "@/model";
import type { Exposure, VarFn } from "@/lib/risk";
import { bisect, preTradeCheck, walkBook, type CheckDeps } from "./check";
import { checkRows } from "./index";

const lvl = (price: number, size: number) => ({ price, size, venue: "pacifica" as const });
// mid 100; asks 101 ×1, 102 ×2, 105 ×10
const BOOK: Book = { bids: [lvl(99, 1), lvl(98, 2)], asks: [lvl(101, 1), lvl(102, 2), lvl(105, 10)], updatedAt: 0 };
const perp = { id: "pacifica:SOL", venue: "pacifica", kind: "perp", symbol: "SOL", costs: { takerFee: 0.001, makerFee: 0, maintMargin: 0.03 } } as Market;
const spot = { id: "solana:MINT", venue: "solana", kind: "spot", symbol: "MINT", address: "MINT" } as Market;
const prediction = { id: "jupiter:M1", venue: "jupiter", kind: "prediction", symbol: "M1" } as Market;

// Jupiter quote recorded for 100 USDC → SOL, desk shape (costUsd = inUsd − outAmount × refPx)
const JUP_QUOTE: SpotQuote = {
  inMint: "EPjFWdd5AufqSSqeM2qACyxTv7AWX2rdbVEjNxZr6TRq",
  outMint: "So11111111111111111111111111111111111111112",
  inAmount: 100,
  outAmount: 0.71342,
  inUsd: 99.99,
  outUsd: 99.81,
  refPx: 140.01,
  costUsd: 99.99 - 0.71342 * 140.01,
  priceImpactPct: "0.0004",
  routeLabel: "Whirlpool",
  quoteId: "q1",
  expiresAt: 0,
};

const fail = () => Promise.reject({ kind: "unknown", message: "down" });
const failing: CheckDeps = { source: { book: fail, spotQuote: fail, predictionQuote: fail }, portfolioVar: fail, base: [] };

test("walkBook: average fill across levels, undefined past depth", () => {
  expect(walkBook(BOOK.asks, 1)).toBe(101);
  expect(walkBook(BOOK.asks, 3)).toBeCloseTo((101 + 204) / 3);
  expect(walkBook(BOOK.asks, 14)).toBeUndefined();
});

test("bisect: largest x in [0, hi] that passes", () => {
  expect(bisect(100, (x) => x <= 37.5)).toBeCloseTo(37.5, 3);
  expect(bisect(100, () => true)).toBe(100);
  expect(bisect(100, () => false)).toBe(0);
});

test("perp: fee + book-walk impact, max size by slippage and margin", async () => {
  const deps = { ...failing, source: { ...failing.source, book: async () => BOOK } };
  const r = await preTradeCheck({ market: perp, side: "buy", size: 3, price: 100, maxSlippageBps: 300 }, deps);
  const avg = 305 / 3;
  expect(r.costUsd).toBeCloseTo(0.001 * 3 * avg + ((avg - 100) / 100) * 3 * avg);
  // 101 alone costs 1.1%; 3 lots ≈ 1.77%; 105 levels push past 3% around size 6
  expect(r.maxSize).toBeGreaterThan(3);
  expect(r.maxSize).toBeLessThan(13);
  const capped = await preTradeCheck({ market: perp, side: "buy", size: 1, price: 100, maxSlippageBps: 300, availableUsd: 101.5, leverage: 2 }, deps);
  expect(capped.maxSize).toBeCloseTo(2, 2);
  expect(r.deltaVar95).toBeUndefined();
});

test("ΔVaR: VaR(portfolio + hypothetical) − VaR(portfolio)", async () => {
  const base: Exposure[] = [{ market: { venue: "pacifica", symbol: "BTC" }, usd: 1000 }];
  const seen: Exposure[][] = [];
  const portfolioVar: VarFn = async (xs) => {
    seen.push(xs);
    return { var95: xs.reduce((s, x) => s + Math.abs(x.usd), 0) * 0.05, var99: 0, es95: 0, coveredUsd: 0, grossUsd: 0, scenarios: 0, notEstimated: [] };
  };
  const r = await preTradeCheck({ market: perp, side: "sell", size: 2, price: 100, maxSlippageBps: 50 }, { ...failing, base, portfolioVar });
  expect(r.deltaVar95).toBeCloseTo(10);
  expect(seen[1]?.at(-1)).toEqual({ market: { venue: "pacifica", symbol: "SOL" }, usd: -200 });
});

test("spot: cost is the quote's costUsd, max size bisects ladder quotes", async () => {
  const asked: SpotQuoteRequest[] = [];
  // cost grows 0.1% per $100
  const spotQuote = async (req: SpotQuoteRequest) => {
    asked.push(req);
    const usd = Number(req.size.value);
    return { ...JUP_QUOTE, costUsd: (usd * usd) / 100_000 };
  };
  const r = await preTradeCheck({ market: spot, side: "buy", size: 100 / 140.01, price: 140.01, maxSlippageBps: 50, quote: JUP_QUOTE }, { ...failing, source: { ...failing.source, spotQuote } });
  expect(r.costUsd).toBeCloseTo(JUP_QUOTE.costUsd);
  expect(asked).toHaveLength(5);
  expect(asked.every((q) => q.mint === "MINT" && q.size.unit === "usd")).toBe(true);
  // 0.5% at $500
  expect((r.maxSize ?? 0) * 140.01).toBeCloseTo(500, 0);
});

test("prediction: cost only", async () => {
  const predictionQuote = async () => ({ contracts: 10, avgPrice: 0.5, notionalUsd: 5, protocolFeeUsd: 0.1, venueFeeUsd: 0.02, feeUsd: 0.12, totalUsd: 5.12, slippageBps: 100, maxPayoutUsd: 10 });
  const r = await preTradeCheck({ market: prediction, side: "buy", size: 10, price: 0.5, maxSlippageBps: 50 }, { ...failing, source: { ...failing.source, predictionQuote } });
  expect(r.costUsd).toBeCloseTo(0.12 + 0.05);
  expect(r.maxSize).toBeUndefined();
  expect(r.deltaVar95).toBeUndefined();
});

test("every input failing: all unavailable, never throws", async () => {
  for (const market of [perp, spot, prediction]) {
    const r = await preTradeCheck({ market, side: "buy", size: 1, price: 100, maxSlippageBps: 50 }, failing);
    expect(r).toEqual({ deltaVar95: undefined, costUsd: undefined, maxSize: undefined });
  }
});

test("slow input times out as unavailable", async () => {
  const hang = () => new Promise<never>(() => {});
  const r = await preTradeCheck({ market: perp, side: "buy", size: 1, price: 100, maxSlippageBps: 50 }, { ...failing, source: { ...failing.source, book: hang }, timeoutMs: 10 });
  expect(r.costUsd).toBeUndefined();
});

test("panel rows: perp and spot show all three, prediction cost only, failures read unavailable", () => {
  const all = { deltaVar95: 12, costUsd: 0.5, maxSize: 3 };
  expect(checkRows(perp, all).map(([k]) => k)).toEqual(["ΔVaR 95", "All-in cost", "Max size"]);
  expect(checkRows(spot, all).map(([k]) => k)).toEqual(["ΔVaR 95", "All-in cost", "Max size"]);
  expect(checkRows(prediction, all).map(([k]) => k)).toEqual(["All-in cost"]);
  expect(checkRows(perp, {}).map(([, v]) => v)).toEqual(["unavailable", "unavailable", "unavailable"]);
  expect(checkRows(perp, "loading").map(([, v]) => v)).toEqual(["…", "…", "…"]);
});
