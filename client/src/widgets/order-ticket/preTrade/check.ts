import { TAKER_FEE } from "@/lib/trading";
import type { Exposure, VarFn } from "@/lib/risk";
import type { DataSource } from "@/data/source";
import type { Book, Level, Market, OrderSide, SpotQuote } from "@/model";

export type CheckInput = {
  market: Market;
  side: OrderSide;
  /** base units (prediction: contracts) */
  size: number;
  price: number;
  maxSlippageBps: number;
  availableUsd?: number;
  leverage?: number;
  quote?: SpotQuote;
};

export type CheckDeps = {
  source: Pick<DataSource, "book" | "spotQuote" | "predictionQuote">;
  portfolioVar: VarFn;
  base: Exposure[];
  timeoutMs?: number;
};

/** undefined = unavailable */
export type CheckResult = { deltaVar95?: number; costUsd?: number; maxSize?: number };

const TIMEOUT_MS = 2_000;
const SPOT_LADDER = [0.5, 1, 2, 5, 10];
const BISECT_STEPS = 40;

/** Average fill for `size` walking `levels` best first; undefined when the book is too thin. */
export function walkBook(levels: Level[], size: number): number | undefined {
  let left = size;
  let usd = 0;
  for (const l of levels) {
    const take = Math.min(left, l.size);
    usd += take * l.price;
    left -= take;
    if (left <= 0) return usd / size;
  }
  return undefined;
}

/** Largest x in [0, hi] where monotone `ok` holds. */
export function bisect(hi: number, ok: (x: number) => boolean): number {
  if (ok(hi)) return hi;
  let lo = 0;
  for (let i = 0; i < BISECT_STEPS; i++) {
    const mid = (lo + hi) / 2;
    if (ok(mid)) lo = mid;
    else hi = mid;
  }
  return lo;
}

function within<T>(p: Promise<T>, ms: number): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => (timer = setTimeout(() => reject(new Error("timeout")), ms)));
  return Promise.race([p, timeout]).finally(() => clearTimeout(timer));
}

const settled = <T>(p: Promise<T>) => p.catch(() => undefined);

function perpCost(book: Book, side: OrderSide, size: number, takerFee: number) {
  const bid = book.bids[0]?.price;
  const ask = book.asks[0]?.price;
  const avg = walkBook(side === "buy" ? book.asks : book.bids, size);
  if (bid === undefined || ask === undefined || avg === undefined) return undefined;
  const mid = (bid + ask) / 2;
  const notional = size * avg;
  return { notional, costUsd: takerFee * notional + (Math.abs(avg - mid) / mid) * notional };
}

async function perp(input: CheckInput, deps: CheckDeps, ms: number): Promise<CheckResult> {
  const { market, side, size, maxSlippageBps, availableUsd, leverage = 1 } = input;
  const book = await within(deps.source.book(market.venue, market.symbol), ms);
  const fee = market.costs?.takerFee ?? TAKER_FEE;
  const levels = side === "buy" ? book.asks : book.bids;
  const ok = (s: number) => {
    const c = perpCost(book, side, s, fee);
    return c !== undefined && c.costUsd <= (c.notional * maxSlippageBps) / 10_000 && (availableUsd === undefined || c.notional <= availableUsd * leverage);
  };
  return { costUsd: perpCost(book, side, size, fee)?.costUsd, maxSize: bisect(levels.reduce((sum, l) => sum + l.size, 0), ok) };
}

async function spot(input: CheckInput, deps: CheckDeps, ms: number): Promise<CheckResult> {
  const { market, side, size, price, maxSlippageBps, availableUsd, quote } = input;
  const notional = size * price;
  const ladder = await Promise.all(
    SPOT_LADDER.map((k) =>
      within(deps.source.spotQuote({ mint: market.address ?? market.symbol, side, size: { unit: "usd", value: (k * notional).toFixed(2) }, slippageBps: maxSlippageBps }), ms).then(
        (q) => ({ usd: k * notional, frac: q.costUsd / (k * notional) }),
      ),
    ),
  );
  // cost/notional linear between ladder quotes, flat below the first
  const frac = (usd: number) => {
    const i = ladder.findIndex((p) => p.usd >= usd);
    const b = ladder[i];
    const a = ladder[i - 1];
    if (!b) return Infinity;
    return a ? a.frac + ((b.frac - a.frac) * (usd - a.usd)) / (b.usd - a.usd) : b.frac;
  };
  const ok = (usd: number) => frac(usd) <= maxSlippageBps / 10_000 && (availableUsd === undefined || usd <= availableUsd);
  const atSize = ladder[SPOT_LADDER.indexOf(1)];
  return { costUsd: quote?.costUsd ?? (atSize && atSize.frac * atSize.usd), maxSize: bisect(ladder.at(-1)!.usd, ok) / price };
}

async function predictionCost({ market, side, size, price }: CheckInput, deps: CheckDeps, ms: number): Promise<CheckResult> {
  const outcome = side === "buy" ? "yes" : "no";
  const q = await within(deps.source.predictionQuote(market.symbol, "buy", outcome, { unit: "usd", value: (size * price).toFixed(2) }), ms);
  return { costUsd: q.feeUsd + (q.notionalUsd * q.slippageBps) / 10_000 };
}

/** Advisory: each part settles on its own, a failed or slow input leaves that part undefined. */
export async function preTradeCheck(input: CheckInput, deps: CheckDeps): Promise<CheckResult> {
  const ms = deps.timeoutMs ?? TIMEOUT_MS;
  const { market, side, size, price } = input;
  if (market.kind === "prediction") {
    const r = await settled(predictionCost(input, deps, ms));
    return { deltaVar95: undefined, costUsd: r?.costUsd, maxSize: undefined };
  }
  const hypo: Exposure = { market: { venue: market.venue, symbol: market.symbol }, usd: (side === "buy" ? 1 : -1) * size * price };
  const [before, after, trade] = await Promise.all([
    settled(within(deps.portfolioVar(deps.base), ms)),
    settled(within(deps.portfolioVar([...deps.base, hypo]), ms)),
    settled(market.kind === "spot" ? spot(input, deps, ms) : perp(input, deps, ms)),
  ]);
  return {
    deltaVar95: before && after && after.var95 - before.var95,
    costUsd: trade?.costUsd ?? input.quote?.costUsd,
    maxSize: trade?.maxSize,
  };
}
