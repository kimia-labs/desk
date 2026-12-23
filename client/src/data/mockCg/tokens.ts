import type { CoinRef, PoolInfo, SpotHit, TokenOverview } from "@/model";
import type { DataSource } from "../source";
import { USDC_MINT } from "@/lib/risk/exposure";
import { VIRTUALS_POOLS } from "./virtuals";

// Foundation fixtures: tokens, pools, search. Mints are real public tokens; every wallet and
// pool address in mockCg is synthetic (`addr`).

/** Synthetic base58 address, 44 chars. `tag` must be base58 (no 0, O, I, l). */
export const addr = (tag: string) => tag.padEnd(44, "1");

const NOW = Math.floor(Date.now() / 1000);
const DAY = 86_400;
export const FARTCOIN = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";
export const BONK = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
const SOL = "So11111111111111111111111111111111111111112";
const USDC = USDC_MINT;

export const POOLS: PoolInfo[] = [
  {
    address: addr("FartRaydiumPoo"),
    dex: "raydium",
    name: "FARTCOIN / SOL",
    baseMint: FARTCOIN,
    baseSymbol: "FARTCOIN",
    quoteMint: SOL,
    quoteSymbol: "SOL",
    priceUsd: 0.82,
    reserveUsd: 18_400_000,
    fdvUsd: 820_000_000,
    volume24hUsd: 41_000_000,
    change24h: 0.034,
    txns24h: { buys: 21_400, sells: 19_800, buyers: 6_100, sellers: 5_300 },
    createdAt: NOW - 420 * DAY,
    feeFrac: 0.0025,
    gtScore: 88,
    poolType: "cpmm",
  },
  {
    address: addr("FartOrcaPoo"),
    dex: "orca",
    name: "FARTCOIN / USDC",
    baseMint: FARTCOIN,
    baseSymbol: "FARTCOIN",
    quoteMint: USDC,
    quoteSymbol: "USDC",
    priceUsd: 0.821,
    reserveUsd: 2_900_000,
    fdvUsd: 821_000_000,
    volume24hUsd: 6_200_000,
    change24h: 0.035,
    createdAt: NOW - 300 * DAY,
    feeFrac: 0.003,
    gtScore: 88,
    poolType: "clmm",
  },
  {
    address: addr("BonkRaydiumPoo"),
    dex: "raydium",
    name: "BONK / SOL",
    baseMint: BONK,
    baseSymbol: "Bonk",
    quoteMint: SOL,
    quoteSymbol: "SOL",
    priceUsd: 0.0000182,
    reserveUsd: 9_100_000,
    fdvUsd: 1_600_000_000,
    volume24hUsd: 12_500_000,
    change24h: -0.018,
    createdAt: NOW - 700 * DAY,
    feeFrac: 0.0025,
    gtScore: 92,
    poolType: "cpmm",
  },
  {
    address: addr("PumpCurvePoo"),
    dex: "pump-fun",
    name: "MOCKPUMP / SOL",
    baseMint: addr("MockPumpMint"),
    baseSymbol: "MOCKPUMP",
    quoteMint: SOL,
    quoteSymbol: "SOL",
    priceUsd: 0.000041,
    reserveUsd: 31_000,
    fdvUsd: 41_000,
    volume24hUsd: 88_000,
    change24h: 1.4,
    createdAt: NOW - 3_600,
    launchpad: { graduationPct: 82.5, completed: false, curvePool: addr("PumpCurvePoo") },
    gtScore: 18,
    poolType: "curve",
  },
];

const poolsOf = (mint: string) => POOLS.filter((p) => p.baseMint === mint);
/** Tokens only the launch feed and graduation radar list; they trade on MOCKPUMP's curve. */
const LAUNCHED: Record<string, string> = { [addr("GradMint")]: "GRAD", [addr("NearlyMint")]: "NEARLY" };
const launched = (mint: string): PoolInfo[] => (LAUNCHED[mint] ? [{ ...POOLS.find((p) => p.launchpad)!, baseMint: mint, baseSymbol: LAUNCHED[mint] }] : []);
const notFound = (what: string): never => {
  throw { kind: "rejected", code: "not_found", message: `${what} not found` };
};

export const overview = (mint: string): TokenOverview => {
  const pools = [...poolsOf(mint), ...launched(mint)];
  const [pool] = pools;
  if (!pool) return notFound("token");
  return {
    market: {
      id: `solana:${mint}`,
      venue: "solana",
      kind: "spot",
      symbol: mint,
      name: `${pool.baseSymbol.toUpperCase()}-SPOT`,
      decimals: 6,
      tick: pool.priceUsd / 10_000,
      isolatedOnly: false,
      address: mint,
      pool: pool.address,
      dex: pool.dex,
    },
    priceUsd: pool.priceUsd,
    change24h: pool.change24h,
    fdvUsd: pool.fdvUsd,
    liquidityUsd: pools.reduce((sum, p) => sum + (p.reserveUsd ?? 0), 0),
    volume24hUsd: pool.volume24hUsd,
    tokenCreatedAt: Math.min(...pools.map((p) => p.createdAt ?? NOW)),
    launchpad: pool.launchpad,
  };
};

const hit = (p: PoolInfo): SpotHit => ({
  mint: p.baseMint,
  symbol: p.baseSymbol,
  name: p.baseSymbol,
  pool: p.address,
  dex: p.dex,
  priceUsd: p.priceUsd,
  liquidityUsd: p.reserveUsd,
  volume24hUsd: p.volume24hUsd,
  poolCreatedAt: p.createdAt,
});

const COINS: CoinRef[] = [
  { id: "fartcoin", symbol: "fartcoin", name: "Fartcoin", solanaMint: FARTCOIN },
  { id: "bonk", symbol: "bonk", name: "Bonk", solanaMint: BONK },
];

export const tokens: Pick<
  DataSource,
  "spotSearch" | "coin" | "tokenOverview" | "tokenPools" | "pool" | "pools" | "poolFilter"
> = {
  async spotSearch(query) {
    const q = query.trim();
    // first pool per mint is its primary
    const primary = POOLS.filter((p, i) => POOLS.findIndex((o) => o.baseMint === p.baseMint) === i);
    return primary.filter((p) => p.baseMint === q || p.baseSymbol.toLowerCase().includes(q.toLowerCase())).map(hit);
  },
  coin: async (id) => COINS.find((c) => c.id === id) ?? notFound("coin"),
  tokenOverview: async (mint) => overview(mint),
  tokenPools: async (mint) => poolsOf(mint),
  pool: async (address) => POOLS.find((p) => p.address === address) ?? notFound("pool"),
  pools: async (addresses) => POOLS.filter((p) => addresses.includes(p.address)),
  async poolFilter({ dexes, fdvMin = 0, sort }) {
    const rows = [...POOLS, ...VIRTUALS_POOLS].filter((p) => (!dexes || dexes.includes(p.dex)) && (p.fdvUsd ?? 0) >= fdvMin);
    return sort === "pool_created_at_desc" ? rows.sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0)) : rows;
  },
};
