import type { Market, Ticker } from "@/model";

export type SortKey = "symbol" | "last" | "change24h" | "volume24h" | "openInterestUsd" | "fundingLong";
export type Row = { market: Market; ticker?: Ticker };

const value = (r: Row, key: SortKey) => (key === "symbol" ? r.market.symbol : r.ticker?.[key]);

/** Filter by coin/name substring, then sort; missing values always last. */
export function screen(rows: Row[], query: string, key: SortKey, desc: boolean): Row[] {
  const q = query.trim().toUpperCase();
  return rows
    .filter((r) => !q || r.market.symbol.toUpperCase().includes(q) || r.market.name.toUpperCase().includes(q))
    .sort((a, b) => {
      const x = value(a, key);
      const y = value(b, key);
      if (x === undefined || y === undefined) return x === y ? 0 : x === undefined ? 1 : -1;
      const c = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
      return desc ? -c : c;
    });
}
