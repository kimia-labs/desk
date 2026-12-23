import type { DeadManStatus, MarginMode, SpotBalance, VenueTwap } from "@/gen";
import type { ErrorDto, Market, OrderRequest, OrderResult, Side, Venue } from "@/model";
import { groupOf } from "@/lib/trading";
import { pairOf } from "@/lib/venueSpot";
import type { DataSource } from "./source";

// What only some venues have: Hyperliquid's spot coins, builder exchanges, own TWAPs and dead man's
// switch, and isolated margin. One state per mock wallet.

const reject = (message: string, code?: string): never => {
  throw { kind: "rejected", code, message } satisfies ErrorDto;
};

export type MockHeld = { venue: Venue; symbol: string; side: Side; size: number; margin: number; marginMode?: MarginMode };
type Deps = {
  market: (venue: Venue, symbol: string) => Market;
  last: (market: Market) => number;
  held: (market: Market) => MockHeld | undefined;
  /** Moves `usd` from the account to the position. */
  addMargin: (p: MockHeld, usd: number) => void;
  cash: (market: Market) => number;
  fill: (market: Market, req: OrderRequest) => OrderResult;
  requireSigner: () => void;
  requireUnderLossLimit: () => void;
};

const freshState = () => ({ modes: new Map<string, MarginMode>(), coins: new Map([["USDC", 1_250], ["HYPE", 14]]), poolCash: 600, twaps: [] as VenueTwap[] });
const MINUTE_MS = 60_000;
const MIN_MINUTES = 5;

export function mockVenue(d: Deps) {
  const states = new Map<string, ReturnType<typeof freshState>>();
  let s = freshState();
  let deadMan: DeadManStatus = { minutes: null, onQuit: false, cancelsAt: null, problem: null };

  const modeOf = (m: Market): MarginMode => (m.isolatedOnly ? "isolated" : (d.held(m)?.marginMode ?? s.modes.get(m.id) ?? "cross"));

  function fillSpot(market: Market, req: OrderRequest, result: OrderResult, price: number): OrderResult {
    if (req.reduceOnly || req.leverage || req.takeProfit || req.stopLoss) reject("spot orders take no leverage, reduce-only or TP/SL");
    const { base, quote } = pairOf(market);
    const has = (token: string) => s.coins.get(token) ?? 0;
    const size = Number(req.size.value);
    const usd = size * price;
    if (req.side === "buy" ? usd > has(quote) : size > has(base)) reject(`Insufficient ${req.side === "buy" ? quote : base}`);
    const sign = req.side === "buy" ? 1 : -1;
    // the fee comes out of what is received
    const kept = 1 - (market.costs?.takerFee ?? 0);
    s.coins.set(base, has(base) + sign * size * (sign > 0 ? kept : 1));
    s.coins.set(quote, has(quote) - sign * usd * (sign < 0 ? kept : 1));
    return { ...result, filledSize: size, avgPrice: price };
  }

  /** Each TWAP keeps up with the clock, like the venue: Desk only watches. */
  function step(now: number) {
    for (const t of [...s.twaps]) {
      const due = t.size * Math.min(1, (now - t.startedAt) / (t.minutes * MINUTE_MS));
      const market = d.market(t.venue, t.symbol);
      const size = Math.floor((due - t.filled) / (market.lot ?? 1) + 1e-9) * (market.lot ?? 1);
      if (size <= 0) continue;
      try {
        const r = d.fill(market, { clientId: crypto.randomUUID(), symbol: t.symbol, side: t.side, kind: { type: "market" }, size: { unit: "base", value: String(size) }, reduceOnly: t.reduceOnly });
        const filled = t.filled + r.filledSize;
        Object.assign(t, { avgPrice: ((t.avgPrice ?? 0) * t.filled + (r.avgPrice ?? 0) * r.filledSize) / filled, filled });
      } catch {
        // like the venue: a slice it can't fill ends the TWAP here
        s.twaps = s.twaps.filter((x) => x !== t);
      }
      if (t.filled >= t.size * (1 - 1e-9)) s.twaps = s.twaps.filter((x) => x !== t);
    }
  }

  function balances(price: (symbol: string) => number, symbols: Record<string, string>): SpotBalance[] {
    return [...s.coins].map(([token, total]) => ({ token, total, held: 0, usd: token === "USDC" ? total : total * price(symbols[token]), symbol: symbols[token] }));
  }

  const api: Pick<DataSource, "marginMode" | "setMarginMode" | "moveMargin" | "venueTwapStart" | "venueTwapCancel" | "deadManGet" | "deadManSet" | "phoenixFeeSet"> = {
    async marginMode(venue, symbol) {
      const market = d.market(venue, symbol);
      return market.kind === "perp" ? modeOf(market) : null;
    },
    async setMarginMode(venue, symbol, mode) {
      d.requireSigner();
      const market = d.market(venue, symbol);
      if (market.kind !== "perp") reject("spot markets have no margin", "spot");
      if (market.isolatedOnly && mode === "cross") reject(`${symbol} is isolated-margin only`, "isolated_only");
      if (d.held(market) && modeOf(market) !== mode) reject("Close the position first: its margin mode can't change while it is open", "open_position");
      s.modes.set(market.id, mode);
    },
    async moveMargin(venue, symbol, side, usd) {
      d.requireSigner();
      const market = d.market(venue, symbol);
      const p = d.held(market);
      if (!p || p.side !== side) return reject("No open position");
      if (p.marginMode !== "isolated") return reject("Cross positions share the account's margin");
      const amount = Number(usd);
      if (amount < 0 && venue === "pacifica") return reject("Pacifica can't take margin out of an open position", "unsupported");
      if (amount > d.cash(market)) return reject("Insufficient balance");
      if (p.margin + amount < (p.size * d.last(market)) / (market.maxLeverage ?? 1)) return reject("Too little margin would be left");
      d.addMargin(p, amount);
    },
    async venueTwapStart(venue, req) {
      d.requireSigner();
      if (venue !== "hyperliquid") reject("TWAP not supported on this venue", "unsupported");
      if (!req.reduceOnly) d.requireUnderLossLimit();
      if (req.minutes < MIN_MINUTES) reject(`A TWAP runs at least ${MIN_MINUTES} minutes`);
      const id = String(Math.floor(Math.random() * 1e6));
      s.twaps = [...s.twaps, { venue, id, symbol: req.symbol, side: req.side, size: Number(req.size), filled: 0, minutes: req.minutes, reduceOnly: req.reduceOnly, startedAt: Date.now() }];
      return id;
    },
    async venueTwapCancel(_venue, _symbol, id) {
      d.requireSigner();
      if (!s.twaps.some((t) => t.id === id)) reject("That TWAP has already ended");
      s.twaps = s.twaps.filter((t) => t.id !== id);
    },
    async deadManGet() {
      return deadMan;
    },
    async deadManSet(minutes, onQuit) {
      d.requireSigner();
      deadMan = { minutes, onQuit, cancelsAt: minutes === null ? null : Date.now() + minutes * MINUTE_MS, problem: null };
      return deadMan;
    },
    async phoenixFeeSet() {},
  };

  return {
    api,
    modeOf,
    fillSpot,
    step,
    balances,
    isPool: (market: Market) => groupOf(market.symbol) !== "",
    poolCash: () => s.poolCash,
    addPoolCash: (usd: number) => void (s.poolCash += usd),
    twaps: (venue: Venue) => s.twaps.filter((t) => t.venue === venue),
    /** Cancel all takes these too. Returns how many. */
    dropTwaps(venue: Venue, symbol?: string) {
      const before = s.twaps.length;
      s.twaps = s.twaps.filter((t) => t.venue !== venue || (symbol !== undefined && t.symbol !== symbol));
      return before - s.twaps.length;
    },
    /** Another wallet is in use. */
    open(wallet: string) {
      s = states.get(wallet) ?? freshState();
      states.set(wallet, s);
    },
  };
}
