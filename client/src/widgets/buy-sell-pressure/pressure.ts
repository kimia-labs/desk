import type { PoolWindow } from "@/model";

const ratio = (a: number, b: number) => (a + b > 0 ? a / (a + b) : undefined);

/** Buy share of USD volume and of unique traders; undefined when the window had no trades. */
export const pressure = (w: PoolWindow) => ({ window: w.window, usd: ratio(w.buyUsd, w.sellUsd), buyers: ratio(w.buyers, w.sellers) });
