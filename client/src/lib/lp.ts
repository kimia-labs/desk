// Placeholder for slice #84 (IL, fees, planner); risk (#69) reads `clAmounts` for LP exposure.

/** Concentrated-liquidity token amounts at price `p` for liquidity `l` on [pa, pb]; only the amounts clamp. */
export function clAmounts(l: number, p: number, pa: number, pb: number): { x: number; y: number } {
  const pc = Math.min(Math.max(p, pa), pb);
  return { x: l * (1 / Math.sqrt(pc) - 1 / Math.sqrt(pb)), y: l * (Math.sqrt(pc) - Math.sqrt(pa)) };
}
