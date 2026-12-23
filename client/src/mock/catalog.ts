import type { Market, NewsItem, Position, PredictionEvent, Venue } from "@/model";

// Mock universe. Shapes = src/model.ts so real Rust feeds swap in without touching widgets.

type PerpSeed = { coin: string; price: number; decimals: number; tick: number; lot: number; maxLeverage: number; venues: Venue[] };

const PERPS: PerpSeed[] = [
  { coin: "SOL", price: 196.61, decimals: 2, tick: 0.01, lot: 0.01, maxLeverage: 20, venues: ["pacifica", "phoenix", "hyperliquid"] },
  { coin: "BTC", price: 97120.5, decimals: 1, tick: 0.5, lot: 0.00001, maxLeverage: 50, venues: ["pacifica", "phoenix", "hyperliquid"] },
  { coin: "ETH", price: 3640.2, decimals: 2, tick: 0.05, lot: 0.0001, maxLeverage: 50, venues: ["pacifica", "phoenix", "hyperliquid"] },
  { coin: "HYPE", price: 24.7, decimals: 3, tick: 0.001, lot: 0.01, maxLeverage: 10, venues: ["pacifica", "hyperliquid"] },
  { coin: "JUP", price: 0.8123, decimals: 4, tick: 0.0001, lot: 1, maxLeverage: 10, venues: ["pacifica"] },
];

export const EVENTS: PredictionEvent[] = [
  {
    id: "sol-mar",
    title: "SOL price on March 31?",
    category: "Crypto",
    endsAt: Date.UTC(2027, 2, 31, 16),
    volumeUsd: 4_820_000,
    source: "Polymarket via Jupiter",
    outcomes: [
      { marketId: "jupiter_predict:sol-300-mar", label: "Above $300" },
      { marketId: "jupiter_predict:sol-250-mar", label: "Above $250" },
      { marketId: "jupiter_predict:sol-200-mar", label: "Above $200" },
    ],
  },
  {
    id: "fed-jan",
    title: "Fed rate cut in January?",
    category: "Economics",
    endsAt: Date.UTC(2027, 0, 28, 19),
    volumeUsd: 12_400_000,
    source: "Polymarket via Jupiter",
    outcomes: [{ marketId: "jupiter_predict:fed-cut-jan", label: "Yes" }],
  },
  {
    id: "btc-120k",
    title: "BTC above $120k by Dec 31?",
    category: "Crypto",
    endsAt: Date.UTC(2026, 11, 31, 23, 59),
    volumeUsd: 8_150_000,
    source: "Polymarket via Jupiter",
    outcomes: [{ marketId: "jupiter_predict:btc-120k", label: "Yes" }],
  },
  {
    id: "sol-etf",
    title: "Solana ETFs pass $1B net inflows in Q1?",
    category: "Crypto",
    endsAt: Date.UTC(2027, 2, 31, 23, 59),
    volumeUsd: 2_310_000,
    source: "Polymarket via Jupiter",
    outcomes: [{ marketId: "jupiter_predict:sol-etf-1b", label: "Yes" }],
  },
];

const PREDICTION_PRICES: Record<string, number> = {
  "sol-300-mar": 0.22,
  "sol-250-mar": 0.41,
  "sol-200-mar": 0.63,
  "fed-cut-jan": 0.31,
  "btc-120k": 0.18,
  "sol-etf-1b": 0.47,
};

const PREDICTION_NAMES: Record<string, string> = {
  "sol-300-mar": "SOL above $300 on Mar 31?",
  "sol-250-mar": "SOL above $250 on Mar 31?",
  "sol-200-mar": "SOL above $200 on Mar 31?",
  "fed-cut-jan": "Fed rate cut in January?",
  "btc-120k": "BTC above $120k by Dec 31?",
  "sol-etf-1b": "SOL ETFs $1B inflows in Q1?",
};

const TAKER_FEES: Record<string, number> = { pacifica: 0.0004, phoenix: 0.00035, hyperliquid: 0.00045 };

/** Hyperliquid's extras: a coin on its spot book, a builder exchange's perp ("xyz") and an isolated-only one. */
const HYPERLIQUID_EXTRAS: (Market & { price: number })[] = [
  { symbol: "@107", name: "HYPE/USDC", kind: "spot" as const, price: 24.68, decimals: 3, lot: 0.01, isolatedOnly: false, costs: { takerFee: 0.0007, makerFee: 0.0004, maintMargin: 0 } },
  { symbol: "xyz:TSLA", name: "xyz:TSLA-PERP", kind: "perp" as const, price: 412.3, decimals: 2, lot: 0.001, maxLeverage: 10, isolatedOnly: false, costs: { takerFee: 0.0009, makerFee: 0.0003, maintMargin: 0.05 } },
  { symbol: "xyz:GOLD", name: "xyz:GOLD-PERP", kind: "perp" as const, price: 4310.5, decimals: 1, lot: 0.0001, maxLeverage: 20, isolatedOnly: true, costs: { takerFee: 0.0009, makerFee: 0.0003, maintMargin: 0.025 } },
].map((m) => ({ ...m, id: `hyperliquid:${m.symbol}`, venue: "hyperliquid" as const, tick: 10 ** -m.decimals, minNotionalUsd: 10 }));

export const MARKETS: Market[] = [
  ...PERPS.flatMap((p) =>
    p.venues.map(
      (venue): Market => ({
        id: `${venue}:${p.coin}`,
        venue,
        kind: "perp",
        symbol: p.coin,
        name: `${p.coin}-PERP`,
        decimals: p.decimals,
        tick: p.tick,
        lot: p.lot,
        maxLeverage: p.maxLeverage,
        isolatedOnly: false,
        // live base-tier taker fees; Pacifica's and Hyperliquid's $10 minimum order
        costs: { takerFee: TAKER_FEES[venue], makerFee: 0.00015, maintMargin: 0.5 / p.maxLeverage },
        minNotionalUsd: venue === "phoenix" ? undefined : 10,
      }),
    ),
  ),
  ...EVENTS.flatMap((e) =>
    e.outcomes.map((o): Market => {
      const symbol = o.marketId.split(":")[1];
      return {
        id: o.marketId,
        venue: "jupiter_predict",
        kind: "prediction",
        symbol,
        name: PREDICTION_NAMES[symbol],
        decimals: 2,
        tick: 0.01,
        isolatedOnly: false,
        eventId: e.id,
      };
    }),
  ),
  ...HYPERLIQUID_EXTRAS.map(({ price: _, ...m }) => m),
];

/** Seed price per market id; perps share a base price across venues. */
export function seedPrice(market: Market) {
  if (market.kind === "prediction") return PREDICTION_PRICES[market.symbol];
  const extra = HYPERLIQUID_EXTRAS.find((m) => m.id === market.id);
  if (extra) return extra.price;
  const base = PERPS.find((p) => p.coin === market.symbol)!.price;
  return market.venue === "phoenix" ? base * 1.0004 : base;
}

/** Collateral (perps) or cash (predictions) per venue; positions add uPnL / value on top. */
export const COLLATERAL: Record<Venue, number> = { pacifica: 6090, phoenix: 4932, hyperliquid: 0, jupiter_predict: 412, solana: 0 };

type PositionSeed = Pick<Position, "venue" | "kind" | "symbol" | "side" | "size" | "entry" | "margin" | "claimable" | "positionPubkey">;

export const POSITION_SEEDS: PositionSeed[] = [
  { venue: "pacifica", kind: "perp", symbol: "SOL", side: "long", size: 12, entry: 188.4, margin: 452.16 },
  { venue: "pacifica", kind: "perp", symbol: "BTC", side: "short", size: 0.05, entry: 98400, margin: 984 },
  { venue: "pacifica", kind: "perp", symbol: "HYPE", side: "long", size: 120, entry: 22.1, margin: 530.4 },
  { venue: "phoenix", kind: "perp", symbol: "SOL", side: "short", size: 8, entry: 199.9, margin: 319.84 },
  { venue: "phoenix", kind: "perp", symbol: "ETH", side: "long", size: 1.2, entry: 3580, margin: 859.2 },
  { venue: "jupiter_predict", kind: "prediction", symbol: "sol-300-mar", side: "yes", size: 500, entry: 0.18, margin: 0 },
  { venue: "jupiter_predict", kind: "prediction", symbol: "fed-cut-jan", side: "no", size: 300, entry: 0.62, margin: 0 },
  { venue: "jupiter_predict", kind: "prediction", symbol: "btc-120k", side: "yes", size: 800, entry: 0.21, margin: 0 },
  // resolved win, not yet claimed → exercises the Claim button
  { venue: "jupiter_predict", kind: "prediction", symbol: "sol-etf-1b", side: "yes", size: 400, entry: 0.4, margin: 0, claimable: true, positionPubkey: "9wQmPdaMockSolEtfPosition1bYesXkT3vLr8sNq2" },
];

const minutesAgo = (m: number) => Date.now() - m * 60_000;

export const NEWS_SEED: NewsItem[] = [
  { id: "n1", source: "The Block", title: "Solana DEX volume tops $4B as memecoin rotation picks up", url: "https://www.theblock.co/", coins: ["SOL"], publishedAt: minutesAgo(3) },
  { id: "n2", source: "Decrypt", title: "Bitcoin holds above $97K ahead of CPI print", url: "https://decrypt.co/", coins: ["BTC"], publishedAt: minutesAgo(11) },
  { id: "n3", source: "Cointelegraph", title: "Ethereum staking queue shrinks to lowest level in six months", url: "https://cointelegraph.com/", coins: ["ETH"], publishedAt: minutesAgo(24) },
  { id: "n4", source: "The Block", title: "Hyperliquid open interest climbs past $9B, HYPE up 6% on the week", url: "https://www.theblock.co/", coins: ["HYPE"], publishedAt: minutesAgo(38) },
  { id: "n5", source: "Decrypt", title: "Jupiter governance vote passes; JUP emissions cut", url: "https://decrypt.co/", coins: ["JUP"], publishedAt: minutesAgo(52) },
  { id: "n6", source: "CryptoPanic", title: "Prediction markets price 31% odds of a January Fed cut", url: "https://cryptopanic.com/", coins: ["BTC", "ETH"], publishedAt: minutesAgo(70) },
  { id: "n7", source: "Cointelegraph", title: "Solana ETF products log fifth straight week of inflows", url: "https://cointelegraph.com/", coins: ["SOL"], publishedAt: minutesAgo(95) },
  { id: "n8", source: "The Block", title: "Phoenix perps adds new RWA markets with weekend trading", url: "https://www.theblock.co/", coins: ["SOL"], publishedAt: minutesAgo(130) },
  { id: "n9", source: "Decrypt", title: "BTC miners sell less than 1% of output in November", url: "https://decrypt.co/", coins: ["BTC"], publishedAt: minutesAgo(180) },
  { id: "n10", source: "Cointelegraph", title: "Pacifica launches agent keys for API traders", url: "https://cointelegraph.com/", coins: ["SOL"], publishedAt: minutesAgo(240) },
];

export const BREAKING_HEADLINES: Pick<NewsItem, "source" | "title" | "coins" | "url">[] = [
  { source: "CryptoPanic", title: "Large SOL transfer to exchange spotted on-chain", coins: ["SOL"], url: "https://cryptopanic.com/" },
  { source: "The Block", title: "BTC funding flips negative on major venues", coins: ["BTC"], url: "https://www.theblock.co/" },
  { source: "Decrypt", title: "ETH gas hits yearly low as L2 activity grows", coins: ["ETH"], url: "https://decrypt.co/" },
  { source: "Cointelegraph", title: "HYPE whale opens $20M long", coins: ["HYPE"], url: "https://cointelegraph.com/" },
];
