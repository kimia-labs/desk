import { groupBy } from "@/lib/groupBy";
import type { OptionIv } from "@/model";

/** Strikes drawn, as a share of the coin's price. */
export const STRIKES = Array.from({ length: 13 }, (_, i) => Math.round(70 + i * 5) / 100);
const MIN_DAYS = 5;
const DAY_MS = 86_400_000;
const EXPIRY_HOUR_UTC = 8;
const MONTHS = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

/** `iv` lines up with STRIKES; null = no listed strikes on both sides, so nothing is drawn there. */
export type VolRow = { expiry: string; days: number; iv: (number | null)[] };

function expiryMs(code: string) {
  const [, day, month, year] = /^(\d{1,2})([A-Z]{3})(\d{2})$/.exec(code) ?? [];
  const m = MONTHS.indexOf(month);
  return m < 0 ? null : Date.UTC(2000 + Number(year), m, Number(day), EXPIRY_HOUR_UTC);
}

/** Out-of-the-money options per expiry, read off at fixed strikes. Expiries within 5 days are left out: too few strikes, wild values. */
export function volGrid(options: OptionIv[], nowMs: number): VolRow[] {
  const byExpiry = groupBy(options, (o) => o.expiry);
  return [...byExpiry]
    .flatMap(([expiry, listed]) => {
      const at = expiryMs(expiry);
      if (at === null || at - nowMs < MIN_DAYS * DAY_MS) return [];
      const points = listed
        .map((o) => ({ x: o.strike / o.forward, iv: o.iv, isCall: o.isCall }))
        .filter((p) => p.isCall === p.x >= 1)
        .sort((a, b) => a.x - b.x);
      const iv = STRIKES.map((x) => {
        const next = points.findIndex((p) => p.x >= x);
        if (next < 0) return null;
        const b = points[next];
        if (b.x === x) return b.iv;
        const a = points[next - 1];
        return a ? a.iv + ((b.iv - a.iv) * (x - a.x)) / (b.x - a.x) : null;
      });
      return iv.some((v) => v !== null) ? [{ expiry, days: Math.round((at - nowMs) / DAY_MS), iv }] : [];
    })
    .sort((a, b) => a.days - b.days);
}
