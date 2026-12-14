import type { DerivTicker } from "@/model";
import type { DataSource } from "../source";

const NOW = Math.floor(Date.now() / 1000);
const HOUR = 3_600;

const TICKERS: DerivTicker[] = [
  { exchange: "hyperliquid", symbol: "SOL", coinId: "solana", price: 180.4, indexPrice: 180.1, fundingRate: 0.0000125, fundingApr: 0.1095, intervalHours: 1, intervalSource: "table", openInterestUsd: 610_000_000, volume24hUsd: 2_100_000_000, lastTradedAt: NOW },
  { exchange: "binance_futures", symbol: "SOLUSDT", coinId: "solana", price: 180.3, indexPrice: 180.1, fundingRate: 0.0001, fundingApr: 0.1095, intervalHours: 8, intervalSource: "assumed", openInterestUsd: 1_900_000_000, volume24hUsd: 9_800_000_000, lastTradedAt: NOW },
  { exchange: "pacifica", symbol: "SOL", coinId: "solana", price: 180.6, indexPrice: 180.1, fundingRate: 0.00004, fundingApr: 0.3504, intervalHours: 1, intervalSource: "table", openInterestUsd: 42_000_000, volume24hUsd: 180_000_000, lastTradedAt: NOW },
];

export const deriv: Pick<DataSource, "derivatives" | "derivHistory"> = {
  derivatives: async () => TICKERS,
  async derivHistory(exchange, symbol, from, to) {
    const row = TICKERS.find((t) => t.exchange === exchange && t.symbol === symbol);
    if (!row) return [];
    const out = [];
    for (let at = Math.ceil(from / HOUR) * HOUR; at <= to; at += HOUR) {
      const drift = 1 + Math.sin(at / (HOUR * 9)) * 0.5;
      out.push({ at, exchange, symbol, fundingRate: (row.fundingRate ?? 0) * drift, fundingApr: (row.fundingApr ?? 0) * drift, openInterestUsd: row.openInterestUsd, price: row.price, indexPrice: row.indexPrice });
    }
    return out;
  },
};
