import { isPerpVenue, type Desk, type MarketRef, type Venue } from "@/model";
import { SOL_MINT, isStable, predictionMaxLoss, type Exposure } from "./exposure";

/** Price move of the exposure's asset as a fraction (−0.2 = −20%); 0 = untouched. */
export type Shock = (e: Exposure) => number;
export type AccountStress = { venue: Venue; pnl: number; liquidated: boolean };
export type StressResult = { pnl: number; accounts: AccountStress[]; predictionMaxLoss: number };

const asset = (e: Exposure) => (e.label ?? e.market.symbol).toUpperCase();
const isSol = (e: Exposure) => asset(e) === "SOL" || e.market.symbol === SOL_MINT;

/** `listed`: spot mints with a CoinGecko coin id; the rest count as memecoins. */
export const PRESETS = (listed: Set<string>): { label: string; shock: Shock }[] => [
  { label: "SOL −20%", shock: (e) => (isSol(e) ? -0.2 : 0) },
  { label: "BTC −15%", shock: (e) => (asset(e) === "BTC" ? -0.15 : 0) },
  { label: "All crypto −30%", shock: (e) => (isStable(e) ? 0 : -0.3) },
  { label: "Memecoins −50%", shock: (e) => (e.market.venue === "solana" && !isStable(e) && !isSol(e) && !listed.has(e.market.symbol) ? -0.5 : 0) },
];

export const assetShock = (name: string, move: number): Shock => (e) => (asset(e) === name.toUpperCase() ? move : 0);

/**
 * Linear `usd × move` per exposure. Perp venues are cross margin: an account whose shocked equity falls
 * under Σ maint × shocked notional is liquidated and loses at most its equity.
 */
export function stress(desk: Desk, exps: Exposure[], shock: Shock, maintMargin: (m: MarketRef) => number): StressResult {
  let pnl = 0;
  const accounts = new Map<Venue, { pnl: number; maint: number }>();
  for (const e of exps) {
    const move = shock(e);
    const venue = e.market.venue;
    if (venue === "merged" || !isPerpVenue(venue)) {
      pnl += e.usd * move;
      continue;
    }
    const a = accounts.get(venue) ?? { pnl: 0, maint: 0 };
    a.pnl += e.usd * move;
    a.maint += maintMargin(e.market) * Math.abs(e.usd * (1 + move));
    accounts.set(venue, a);
  }
  const rows = desk.venues.flatMap((v): AccountStress[] => {
    const a = accounts.get(v.venue);
    if (!a) return [];
    const liquidated = v.equityUsd + a.pnl < a.maint;
    return [{ venue: v.venue, pnl: liquidated ? Math.max(a.pnl, -v.equityUsd) : a.pnl, liquidated }];
  });
  const maxLoss = predictionMaxLoss(desk);
  return { pnl: pnl + rows.reduce((s, r) => s + r.pnl, 0) - maxLoss, accounts: rows, predictionMaxLoss: maxLoss };
}
