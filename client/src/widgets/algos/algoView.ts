import type { AlgoState, AlgoStatus } from "@/gen";

const ACTIVE: AlgoStatus[] = ["running", "paused"];

export const isActive = (a: AlgoState) => ACTIVE.includes(a.status);

/** Filled share 0–100 (0 when the size is unknown). */
export function algoProgress(a: AlgoState) {
  const size = Number(a.spec.size);
  return size > 0 ? Math.min(100, (Number(a.filled) / size) * 100) : 0;
}

/** Running and paused first, then the most recently changed. */
export function sortAlgos(list: AlgoState[]) {
  return [...list].sort((a, b) => Number(isActive(b)) - Number(isActive(a)) || b.updatedAt - a.updatedAt);
}
