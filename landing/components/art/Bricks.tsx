import type { ReactNode } from "react";
import { rng } from "@/lib/rng";

/** Rows of offset gradient blocks (the two product cards). */
export function Bricks({ a, b, seed }: { a: string; b: string; seed: number }) {
  const r = rng(seed);
  const rows = 5;
  const h = 237 / rows;
  const blocks: ReactNode[] = [];
  for (let i = 0; i < rows; i++) {
    let x = -r() * 120;
    let k = 0;
    while (x < 450) {
      const w = 90 + r() * 200;
      const light = (i + k) % 2 === 0;
      blocks.push(
        <rect
          key={`${i}-${k}`}
          x={x}
          y={i * h}
          width={w + 1}
          height={h + 0.5}
          fill={`url(#br${seed}${light ? "l" : "d"})`}
        />,
      );
      x += w;
      k++;
    }
  }
  return (
    <svg
      viewBox="0 0 450 237"
      width="100%"
      height="237"
      preserveAspectRatio="none"
      aria-hidden
      style={{ display: "block" }}
    >
      <defs>
        <linearGradient id={`br${seed}l`} x1="0" x2="1">
          <stop offset="0" stopColor={b} />
          <stop offset="1" stopColor={a} />
        </linearGradient>
        <linearGradient id={`br${seed}d`} x1="0" x2="1">
          <stop offset="0" stopColor={a} />
          <stop offset="1" stopColor={b} />
        </linearGradient>
      </defs>
      {blocks}
    </svg>
  );
}
