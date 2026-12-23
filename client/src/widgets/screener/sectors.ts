import { groupBy } from "@/lib/groupBy";
import type { Row } from "./rows";

const OTHER = "Other";
/** Sorted by hand: venues don't send a sector. A coin missing here shows under Other. */
const SECTORS: Record<string, string> = {
  Majors: "BTC ETH SOL XRP BNB ADA DOGE LTC BCH",
  Chains: "NEAR AVAX SUI STRK ARB MON ICP ZK MEGA",
  DeFi: "HYPE UNI AAVE ENA LINK JUP CRV LDO ASTER LIT",
  AI: "TAO VIRTUAL VVV KAITO WLD",
  Privacy: "ZEC XMR",
  Memes: "PUMP PENGU KPEPE WIF FARTCOIN USELESS TRUMP PIPPIN KSHIB KBONK",
  Stocks: "NVDA SP500 MU QQQ TSLA PLTR CRCL GOOGL SAMSUNG SNDK MSTR HOOD META SKHYNIX",
  "Metals, energy, FX": "PAXG XAU CL PLATINUM XAG NATGAS COPPER EURUSD USDJPY URNM",
};
const SECTOR_OF = new Map(Object.entries(SECTORS).flatMap(([sector, coins]) => coins.split(" ").map((c) => [c, sector] as const)));

export type Sector = { name: string; rows: Row[]; volume: number; change: number };

/** Rows with volume by sector; `change` is weighted by volume. */
export function bySector(rows: Row[]): Sector[] {
  const traded = rows.filter((r) => (r.ticker?.volume24h ?? 0) > 0);
  return [...groupBy(traded, (r) => SECTOR_OF.get(r.market.symbol.toUpperCase()) ?? OTHER)].map(([name, group]) => {
    const volume = group.reduce((n, r) => n + r.ticker!.volume24h!, 0);
    return { name, rows: group, volume, change: group.reduce((n, r) => n + r.ticker!.change24h * r.ticker!.volume24h!, 0) / volume };
  });
}
