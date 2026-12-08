import type { ReactNode } from "react";
import { rng } from "@/lib/rng";

const PX = 24;
const COLS = 20;
const ROWS = 20;
const BAND_ROWS = [6, 10];

/** Pixel field for the trader cards: a grid of square pixels with a little brightness jitter,
 *  and the card's stripe colour stepped into pixel rows across the middle. */
export function PixelField({ band, seed }: { band: string; seed: number }) {
  const r = rng(seed);
  const cells: ReactNode[] = [];
  for (let y = 0; y < ROWS; y++) {
    // stripe rows: every other pixel row inside BAND_ROWS, frayed at the edges
    const inBand = y >= BAND_ROWS[0] && y <= BAND_ROWS[1] && (y - BAND_ROWS[0]) % 2 === 0;
    for (let x = 0; x < COLS; x++) {
      const jitter = r();
      if (inBand && jitter > 0.08) {
        cells.push(
          <rect
            key={`${x}-${y}`}
            x={x * PX}
            y={y * PX}
            width={PX - 1}
            height={PX - 1}
            fill={band}
            opacity={0.55 + jitter * 0.3}
          />,
        );
      } else if (jitter < 0.18) {
        cells.push(
          <rect
            key={`${x}-${y}`}
            x={x * PX}
            y={y * PX}
            width={PX - 1}
            height={PX - 1}
            fill={jitter < 0.09 ? "#000" : "#fff"}
            opacity="0.1"
          />,
        );
      }
    }
  }
  return (
    <svg aria-hidden width="100%" height="100%" style={{ position: "absolute", inset: 0, display: "block" }}>
      {/* pixel gaps: a 1px darker grid line between every pixel */}
      <defs>
        <pattern id={`px-grid-${seed}`} width={PX} height={PX} patternUnits="userSpaceOnUse">
          <path d={`M${PX - 0.5},0 V${PX} M0,${PX - 0.5} H${PX}`} stroke="rgba(0,0,0,0.12)" />
        </pattern>
      </defs>
      {cells}
      <rect width="100%" height="100%" fill={`url(#px-grid-${seed})`} />
    </svg>
  );
}
