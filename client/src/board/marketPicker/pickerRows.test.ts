import { expect, test } from "bun:test";
import type { Market, Ticker, Venue } from "@/model";
import { changeAbs, pickerRows } from "./pickerRows";

const market = (venue: Venue, symbol: string, kind: Market["kind"] = "perp"): Market =>
  ({ id: `${venue}:${symbol}`, venue, symbol, name: `${symbol}-PERP`, kind }) as Market;
const ticker = (marketId: string, volume24h: number, change24h = 0, fundingLong?: number): Ticker =>
  ({ marketId, last: 100, change24h, volume24h, fundingLong }) as Ticker;

const MARKETS = [
  market("pacifica", "BTC"),
  market("pacifica", "ETH"),
  market("pacifica", "SOL"),
  market("phoenix", "SOL"),
  market("phoenix", "BTC"),
  market("jupiter_predict", "SOLX", "prediction"),
];
const TICKERS: Record<string, Ticker> = {
  "pacifica:BTC": ticker("pacifica:BTC", 50, 0.01),
  "phoenix:BTC": ticker("phoenix:BTC", 10, -0.05),
  "pacifica:ETH": ticker("pacifica:ETH", 30, 0.02, 0.0001),
  "pacifica:SOL": ticker("pacifica:SOL", 40, 0.03),
  "phoenix:SOL": ticker("phoenix:SOL", 45, 0.04),
};
const BASE = { markets: MARKETS, tickers: TICKERS, venue: "all", category: "all", query: "", favorites: [], sort: null } as const;
const keys = (input: Partial<Parameters<typeof pickerRows>[0]>) => pickerRows({ ...BASE, ...input }).map((r) => r.key);

test("onlyKind leaves other kinds out entirely", () => {
  expect(keys({ onlyKind: "prediction" })).toEqual(["jupiter_predict:SOLX"]);
  expect(keys({ onlyKind: "perp" })).not.toContain("jupiter_predict:SOLX");
});

test("a venue's own spot market is listed, but not for widgets that show Solana tokens", () => {
  const markets = [...MARKETS, market("hyperliquid", "@107", "spot"), market("solana", "Mint", "spot")];
  expect(keys({ markets, category: "spot" })).toEqual(["hyperliquid:@107", "solana:Mint"]);
  expect(keys({ markets, onlyKind: "spot" })).toEqual(["solana:Mint"]);
  // never offered as one coin's merged perp book
  expect(keys({ markets, category: "spot", allowsMerged: true })).not.toContain("merged:@107");
});

test("prediction rows carry only what Jupiter reports: Yes price, event volume and end", () => {
  const solx = { ...market("jupiter_predict", "SOLX", "prediction"), eventId: "ev1" };
  const event = { id: "ev1", title: "SOL above $300?", category: "crypto", endsAt: 1_800_000_000_000, volumeUsd: 42_000, source: "x", outcomes: [] };
  const [row] = pickerRows({
    ...BASE,
    markets: [solx],
    tickers: { [solx.id]: { ...ticker(solx.id, 0, 0.5, 0.001), last: 0.62 } },
    events: [event],
  });
  expect(row.event?.id).toBe("ev1");
  expect(row.metrics).toEqual({ last: 0.62, volume: 42_000, ends: 1_800_000_000_000 });
});

test("default: coins by total volume desc, venues adjacent in venue order", () => {
  expect(keys({})).toEqual(["pacifica:SOL", "phoenix:SOL", "pacifica:BTC", "phoenix:BTC", "pacifica:ETH", "jupiter_predict:SOLX"]);
});

test("search: filter then searchMarkets rank, grouped by coin", () => {
  expect(keys({ query: "sol" })).toEqual(["pacifica:SOL", "phoenix:SOL", "jupiter_predict:SOLX"]);
  expect(keys({ query: "sol", venue: "phoenix" })).toEqual(["phoenix:SOL"]);
});

test("sort by market keeps a coin's venues adjacent", () => {
  expect(keys({ sort: { key: "market", desc: true } })).toEqual([
    "jupiter_predict:SOLX",
    "pacifica:SOL",
    "phoenix:SOL",
    "pacifica:ETH",
    "pacifica:BTC",
    "phoenix:BTC",
  ]);
});

test("numeric sort is per row, missing values last both ways", () => {
  expect(keys({ sort: { key: "change", desc: true } })).toEqual([
    "phoenix:SOL",
    "pacifica:SOL",
    "pacifica:ETH",
    "pacifica:BTC",
    "phoenix:BTC",
    "jupiter_predict:SOLX",
  ]);
  expect(keys({ sort: { key: "change", desc: false } }).at(-1)).toBe("jupiter_predict:SOLX");
});

test("categories and favorites", () => {
  expect(keys({ category: "predictions" })).toEqual(["jupiter_predict:SOLX"]);
  expect(keys({ category: "perps" })).not.toContain("jupiter_predict:SOLX");
  expect(keys({ category: "favorites", favorites: ["pacifica:ETH", "merged:BTC"], allowsMerged: true })).toEqual(["merged:BTC", "pacifica:ETH"]);
});

test("merged row per perp coin, only with All venues and allowsMerged; sums volume", () => {
  const rows = pickerRows({ ...BASE, allowsMerged: true });
  const merged = rows.filter((r) => r.ref.venue === "merged");
  expect(merged.map((r) => r.key)).toEqual(["merged:SOL", "merged:BTC", "merged:ETH"]);
  expect(merged[1].metrics.volume).toBe(60);
  expect(keys({ allowsMerged: true, venue: "pacifica" }).some((k) => k.startsWith("merged"))).toBe(false);
  expect(keys({}).some((k) => k.startsWith("merged"))).toBe(false);
});

test("8h funding from hourly; abs change from last and fraction", () => {
  const eth = pickerRows({ ...BASE }).find((r) => r.key === "pacifica:ETH");
  expect(eth?.metrics.funding).toBeCloseTo(0.0008);
  expect(changeAbs(110, 0.1)).toBeCloseTo(10);
});

const MINT = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";
const hit = { mint: MINT, symbol: "Fartcoin", name: "Fartcoin", pool: "P1", dex: "raydium", priceUsd: 1.2, volume24hUsd: 5_000 };

test("spot search hits not yet listed come after local matches, as spot rows", () => {
  const rows = pickerRows({ ...BASE, query: "fart", spotHits: [hit] });
  expect(rows.map((r) => r.key)).toEqual([`solana:${MINT}`]);
  expect(rows[0].ref).toEqual({ symbol: MINT, venue: "solana" });
  expect(rows[0].market?.kind).toBe("spot");
  expect(rows[0].metrics).toEqual({ last: 1.2, volume: 5_000 });
  expect(rows[0].market?.decimals).toBe(3);
  expect(pickerRows({ ...BASE, query: "fart", spotHits: [{ ...hit, priceUsd: 0.0000004567 }] })[0].market?.decimals).toBe(10);
  expect(keys({ category: "perps", spotHits: [hit] })).not.toContain(`solana:${MINT}`);
});

test("spot category; a listed token is not repeated by its hit", () => {
  const listed = market("solana", MINT, "spot");
  const rows = pickerRows({ ...BASE, markets: [...MARKETS, listed], category: "spot", spotHits: [hit] });
  expect(rows.map((r) => r.key)).toEqual([`solana:${MINT}`]);
  expect(rows[0].market).toBe(listed);
});
