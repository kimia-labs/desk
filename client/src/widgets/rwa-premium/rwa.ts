import type { RwaQuote } from "@/model";

/** CoinGecko `rwaId` → Desk Phoenix perp symbol. */
export const PHOENIX: Record<string, string> = { tesla: "TSLA", nvidia: "NVDA", gold: "GOLD" };

/** tokenPx / refPx − 1; undefined without both prices. */
export const premium = (token?: number, ref?: number) => (token !== undefined && ref ? token / ref - 1 : undefined);

/** A Phoenix index beats the server's CoinGecko index. */
export const withPhoenix = (q: RwaQuote, index?: number): RwaQuote =>
  index ? { ...q, refPriceUsd: index, refSource: "phoenix", premium: premium(q.tokenPriceUsd, index) } : q;

// shortcut: 2026 NYSE full-day closures only (no early closes), extend the list for 2027.
const HOLIDAYS = new Set(["2026-01-01", "2026-01-19", "2026-02-16", "2026-04-03", "2026-05-25", "2026-06-19", "2026-07-03", "2026-09-07", "2026-11-26", "2026-12-25"]);
const ET = new Intl.DateTimeFormat("en-US", { timeZone: "America/New_York", weekday: "short", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

/** NYSE regular session, 9:30–16:00 ET. */
export function nyseOpen(at: Date): boolean {
  const p = Object.fromEntries(ET.formatToParts(at).map((x) => [x.type, x.value]));
  if (p.weekday === "Sat" || p.weekday === "Sun" || HOLIDAYS.has(`${p.year}-${p.month}-${p.day}`)) return false;
  const min = Number(p.hour) * 60 + Number(p.minute);
  return min >= 9 * 60 + 30 && min < 16 * 60;
}

export type Status = "open" | "market closed" | "stale";

/** Stocks/ETFs follow NYSE hours; commodities go stale when the last 3 index reads match (≥ 2 ticks). */
export function status(assetType: string, at: Date, refs: number[]): Status {
  if (assetType !== "commodity") return nyseOpen(at) ? "open" : "market closed";
  return refs.length >= 3 && refs.every((r) => r === refs[0]) ? "stale" : "open";
}
