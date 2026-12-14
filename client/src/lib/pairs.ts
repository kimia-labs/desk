import type { DataSource } from "@/data/source";
import type { PairLeg, PairState } from "@/gen";
import { VENUE_LABEL, type Market, type Position, type Ticker } from "@/model";
import { TAKER_FEE } from "@/lib/trading";

// Funding-arb math: pure, shared by the Funding arb widget, the pair ticket and Positions.
// Rates are hourly fractions, positive = longs pay shorts (same on both venues).

/** [Pacifica symbol, Phoenix symbol]. Mirrors Rust desk_engine::pair::ALIASES (SKHYNIX/SKHY left out: different contract). */
export const PAIR_ALIASES: [string, string][] = [
  ["XAU", "GOLD"],
  ["XAG", "SILVER"],
  ["CL", "WTIOIL"],
];

export const HOURS_PER_YEAR = 24 * 365;
export const DEFAULT_HOLD_HOURS = 168;
export const LIQ_ALERT = 0.1;
export const DRIFT_ALERT = 0.05;

/** 168 → "7d", 36 → "36h" */
export const holdLabel = (hours: number) => (hours % 24 === 0 ? `${hours / 24}d` : `${hours}h`);

const phoenixSymbolFor = (pacificaSymbol: string) => PAIR_ALIASES.find(([a]) => a === pacificaSymbol)?.[1] ?? pacificaSymbol;
export const feeOf = (m: Market) => m.costs?.takerFee ?? TAKER_FEE;

export type Quote = {
  /** rShort − rLong per hour, ≥ 0 */
  spread: number;
  spreadApr: number;
  /** open + close on both venues, fraction of notional */
  roundTripFee: number;
  breakEvenHours: number;
  netApr: number;
};

export function quote(rLong: number, rShort: number, feeLong: number, feeShort: number, holdHours: number): Quote {
  const spread = rShort - rLong;
  const roundTripFee = 2 * (feeLong + feeShort);
  return {
    spread,
    spreadApr: spread * HOURS_PER_YEAR,
    roundTripFee,
    breakEvenHours: spread > 0 ? roundTripFee / spread : Infinity,
    netApr: spread * HOURS_PER_YEAR - (roundTripFee * HOURS_PER_YEAR) / holdHours,
  };
}

export type ArbRow = {
  coin: string;
  pacifica: Market;
  phoenix: Market;
  long: Market;
  short: Market;
  pacificaRate?: number;
  phoenixRate?: number;
  quote?: Quote;
  /** why Open is off, else undefined */
  blocked?: string;
};

/** Every coin listed as a perp on both Pacifica and Phoenix, sorted by net APR (unpriced last). */
export function arbRows(markets: Market[], tickers: Record<string, Ticker>, holdHours: number): ArbRow[] {
  const phoenix = new Map(markets.filter((m) => m.venue === "phoenix" && m.kind === "perp").map((m) => [m.symbol, m]));
  const rows = markets.flatMap((pac): ArbRow[] => {
    const phx = pac.venue === "pacifica" && pac.kind === "perp" ? phoenix.get(phoenixSymbolFor(pac.symbol)) : undefined;
    if (!phx) return [];
    const pacificaRate = tickers[pac.id]?.fundingLong;
    const phoenixRate = tickers[phx.id]?.fundingLong;
    const priced = pacificaRate !== undefined && phoenixRate !== undefined;
    // short the higher-rate venue (shorts receive the rate), long the lower
    const shortPacifica = priced && pacificaRate > phoenixRate;
    const [long, short] = shortPacifica ? [phx, pac] : [pac, phx];
    const isolated = [pac, phx].find((m) => m.isolatedOnly);
    return [
      {
        coin: pac.symbol,
        pacifica: pac,
        phoenix: phx,
        long,
        short,
        pacificaRate,
        phoenixRate,
        quote: priced
          ? shortPacifica
            ? quote(phoenixRate, pacificaRate, feeOf(long), feeOf(short), holdHours)
            : quote(pacificaRate, phoenixRate, feeOf(long), feeOf(short), holdHours)
          : undefined,
        blocked: isolated ? `${VENUE_LABEL[isolated.venue]} ${isolated.symbol} is isolated-margin only` : undefined,
      },
    ];
  });
  return rows.sort((a, b) => (b.quote?.netApr ?? -Infinity) - (a.quote?.netApr ?? -Infinity));
}

export type LegMetrics = { leg: PairLeg; mark?: number; uPnl: number; held: number; liqDistance?: number };

export type PairMetrics = {
  long: LegMetrics;
  short: LegMetrics;
  uPnl: number;
  fundingUsd: number;
  fundingEstimated: boolean;
  /** base units, actual long − actual short */
  netDelta: number;
  drift: number;
  /** rShort − rLong per hour now; negative = the pair pays */
  spread?: number;
};

const marketId = (l: PairLeg) => `${l.venue}:${l.symbol}`;

function legMetrics(leg: PairLeg, side: "long" | "short", positions: Position[], tickers: Record<string, Ticker>): LegMetrics {
  const size = Number(leg.size);
  const position = positions.find((p) => p.venue === leg.venue && p.symbol === leg.symbol && p.side === side);
  // spot is tokens in the wallet, not a position
  const held = leg.venue === "solana" ? size : Math.min(size, position?.size ?? 0);
  const mark = tickers[marketId(leg)]?.mark ?? position?.mark;
  const sign = side === "long" ? 1 : -1;
  const uPnl = mark !== undefined && leg.entry != null ? (mark - leg.entry) * size * sign : 0;
  const liqDistance = position?.liqPx && mark ? Math.abs(mark - position.liqPx) / mark : undefined;
  return { leg, mark, uPnl, held, liqDistance };
}

export function pairMetrics(pair: PairState, positions: Position[], tickers: Record<string, Ticker>): PairMetrics {
  const long = legMetrics(pair.long, "long", positions, tickers);
  const short = legMetrics(pair.short, "short", positions, tickers);
  const netDelta = long.held - short.held;
  const largest = Math.max(Number(pair.long.size), Number(pair.short.size));
  const rLong = pair.long.venue === "solana" ? 0 : tickers[marketId(pair.long)]?.fundingLong;
  const rShort = tickers[marketId(pair.short)]?.fundingLong;
  return {
    long,
    short,
    uPnl: long.uPnl + short.uPnl,
    fundingUsd: pair.long.fundingUsd + pair.short.fundingUsd,
    fundingEstimated: pair.long.fundingEstimated || pair.short.fundingEstimated,
    netDelta,
    drift: largest > 0 ? Math.abs(netDelta) / largest : 0,
    spread: rLong !== undefined && rShort !== undefined ? rShort - rLong : undefined,
  };
}

export type PairAlert = "liquidation" | "drift" | "spread";

export const ALERT_TEXT: Record<PairAlert, string> = {
  liquidation: "a leg is within 10% of liquidation",
  drift: "hedge drifted over 5%",
  spread: "funding spread flipped: the pair now pays",
};

export function pairAlerts(m: PairMetrics): PairAlert[] {
  const alerts: PairAlert[] = [];
  if ([m.long, m.short].some((l) => l.liqDistance !== undefined && l.liqDistance < LIQ_ALERT)) alerts.push("liquidation");
  if (m.drift > DRIFT_ALERT) alerts.push("drift");
  if (m.spread !== undefined && m.spread < 0) alerts.push("spread");
  return alerts;
}

/** Coin label: the Pacifica symbol (XAU, not GOLD); the perp's for a spot long (keyed by mint). */
export const pairCoin = (p: PairState) => (p.short.venue === "pacifica" || p.long.venue === "solana" ? p.short : p.long).symbol;

/** Spot long leg for a perp coin: the token CoinGecko lists as that coin's Solana mint, so a same-ticker copycat never matches. */
export async function spotLeg(coin: string, src: Pick<DataSource, "spotSearch" | "tokenOverview" | "coin">): Promise<{ market: Market; coinId: string }> {
  const hits = (await src.spotSearch(coin)).filter((h) => h.symbol.toUpperCase() === coin).slice(0, 3);
  for (const h of hits) {
    const { market, coinId } = await src.tokenOverview(h.mint);
    const ref = coinId ? await src.coin(coinId) : undefined;
    if (ref?.solanaMint === h.mint) return { market, coinId: ref.id };
  }
  throw new Error(`No CoinGecko-listed Solana token for ${coin}`);
}

/** Pairs holding something (shown in Positions, watched for alerts). */
export const isHeld = (p: PairState) => p.status === "open" || p.status === "unhedged" || p.status === "opening" || p.status === "closing";
