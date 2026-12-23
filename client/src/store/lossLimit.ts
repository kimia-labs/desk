import { create } from "zustand";
import { source } from "@/data/source";
import type { LossLimit } from "@/gen";

/** Rust owns the limit and enforces it; this is the last status read. */
export const useLossLimit = create<{ status: LossLimit | null }>(() => ({ status: null }));

export async function refreshLossLimit() {
  const status = await source.lossLimitGet();
  useLossLimit.setState({ status });
  return status;
}

export async function setLossLimit(limitUsd: number | null, flatten: boolean) {
  useLossLimit.setState({ status: await source.lossLimitSet(limitUsd, flatten) });
}
