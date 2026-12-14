import type { SectorMove } from "@/model";

export type Tile = SectorMove & { marketCapUsd: number; change24h: number };

/** Biggest `n` sectors with a 24h move, largest first. */
export function heat(sectors: SectorMove[], n: number): Tile[] {
  return sectors
    .filter((s): s is Tile => s.marketCapUsd !== undefined && s.change24h !== undefined)
    .sort((a, b) => b.marketCapUsd - a.marketCapUsd)
    .slice(0, n);
}

/** Tile tint strength: |change| fraction scaled so ±10% is full colour. */
export const strength = (change: number) => Math.min(Math.abs(change) / 0.1, 1);
